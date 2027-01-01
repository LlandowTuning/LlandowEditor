use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use le_core::{
    checksum::{Algorithm, Block, ChecksumsFile, Order, Storage},
    edit::Proposal,
    patches::PatchEntry,
};
#[test]
fn override_binds_target_and_does_not_bypass_checksum_storage() {
    let dir = tempfile::tempdir().unwrap();
    let p = Project::create(&dir.path().join("test.ltproj"), "Test", vec![3; 32]).unwrap();
    let mut g = crate::app::session::project_grid(&p, 1.);
    let mut patch =
        PatchDef::new("Change", &p.active_element().element_id, vec![PatchEntry { address: 12, original: vec![2], patched: vec![9] }]);
    let accepted = Override::capture(&p, &g, "one", &patch, true);
    assert!(!accepted.valid(&p, &g, "two", &patch, true));
    assert!(!accepted.valid(&p, &g, "one", &patch, false));
    let registry = Registry::default();
    assert!(propose(&p, &g, &registry, &patch, true, false).is_err());
    let action = propose(&p, &g, &registry, &patch, true, true).unwrap();
    g.commit(action);
    g.undo();
    assert!(!accepted.valid(&p, &g, "one", &patch, true));
    let accepted = Override::capture(&p, &g, "one", &patch, true);
    patch.entries[0].patched[0] = 8;
    assert!(!accepted.valid(&p, &g, "one", &patch, true));
    let mut file = ChecksumsFile::new();
    file.blocks.push(Block::new(
        "Block",
        Algorithm::MULTIPOINT,
        std::iter::once(0..8).collect(),
        Storage { offset: 12, order: Order::Little, with_complement: false },
    ));
    le_core::project::checksums::save(p.root(), &file).unwrap();
    assert!(propose(&p, &g, &registry, &patch, true, true).unwrap_err().contains("checksum storage"));
}

struct State {
    grid: HexGrid,
    maps: MapsUi,
    project: Project,
    _dir: tempfile::TempDir,
}

/// A 64-byte file of threes with the Patches window open.
fn harness() -> Harness<'static, State> {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::create(&dir.path().join("p.ltproj"), "p", vec![3; 64]).unwrap();
    let grid = crate::app::session::project_grid(&project, 1.);
    let mut maps = MapsUi::new();
    maps.patches_open = true;
    let mut h = crate::test_harness().with_size([1100., 800.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, s: &mut State| s.maps.patches_window(ui.ctx(), &mut s.project, &mut s.grid),
        State { grid, maps, project, _dir: dir },
    );
    h.run_steps(3);
    h
}

fn run(at: u64, original: &[u8], patched: &[u8]) -> PatchEntry {
    PatchEntry { address: at, original: original.to_vec(), patched: patched.to_vec() }
}

fn add_pack(h: &mut Harness<'static, State>, name: &str, patch: &str, element: Option<&str>, entries: Vec<PatchEntry>) -> String {
    let s = h.state_mut();
    let element = element.map_or_else(|| s.project.active_element().element_id.clone(), str::to_owned);
    let mut pack = Pack::new(name, Origin::User);
    pack.patches.push(PatchDef::new(patch, &element, entries));
    let id = pack.pack_id.clone();
    s.project.save_pack(pack).unwrap();
    h.run_steps(3);
    id
}

fn write(h: &mut Harness<'static, State>, at: usize, bytes: &[u8]) {
    let s = h.state_mut();
    let edit = Proposal::bytes(&s.grid.image, at, bytes, "type").unwrap();
    s.grid.commit(edit);
    h.run_steps(3);
}

fn click(h: &mut Harness<'static, State>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

fn disabled(h: &Harness<'static, State>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

fn bytes<'a>(h: &'a Harness<'_, State>, range: std::ops::Range<usize>) -> &'a [u8] {
    &h.state().grid.image.data()[range]
}

fn note<'a>(h: &'a Harness<'_, State>) -> &'a str {
    h.state().maps.patches.note.as_ref().map_or("", |(text, _)| text.as_str())
}

fn patches(h: &Harness<'_, State>) -> Vec<(String, PatchDef)> {
    h.state().project.pack_list().flat_map(|(p, _)| p.patches.iter().map(|x| (p.pack_id.clone(), x.clone()))).collect()
}

#[test]
fn a_patch_shows_where_it_stands_and_offers_only_what_makes_sense() {
    let mut h = harness();
    h.get_by_label_contains("No patches for this file");
    add_pack(&mut h, "P", "Immo", None, vec![run(4, &[3], &[9]), run(8, &[3], &[9])]);
    h.get_by_label("not applied");
    assert!(!disabled(&h, "Apply"));
    assert!(disabled(&h, "Remove"));

    write(&mut h, 4, &[9]);
    h.get_by_label("partly applied");
    assert!(!disabled(&h, "Apply") && !disabled(&h, "Remove"));
    click(&mut h, "Apply");
    assert_eq!((bytes(&h, 4..5), bytes(&h, 8..9)), (&[9][..], &[9][..]));
    // Only the run that was still off is written.
    assert_eq!(note(&h), "apply patch Immo: 1 byte written");
    h.get_by_label("applied");
    assert!(disabled(&h, "Apply"));
    click(&mut h, "Remove");
    assert_eq!((bytes(&h, 4..5), bytes(&h, 8..9)), (&[3][..], &[3][..]));
    assert_eq!(note(&h), "remove patch Immo: 2 bytes written");
    h.state_mut().grid.undo();
    assert_eq!(bytes(&h, 8..9), [9], "one removal is one undo step");
}

#[test]
fn a_patch_past_the_end_of_the_file_cannot_be_applied_or_removed() {
    let mut h = harness();
    add_pack(&mut h, "P", "Too far", None, vec![run(63, &[3, 3], &[9, 9])]);
    h.get_by_label("past the end of the file");
    assert!(disabled(&h, "Apply") && disabled(&h, "Remove"));
}

#[test]
fn only_switched_on_packs_and_this_memory_list_their_patches() {
    let mut h = harness();
    add_pack(&mut h, "Other memory", "Elsewhere", Some("second"), vec![run(4, &[3], &[9])]);
    let off = add_pack(&mut h, "Off", "Switched off", None, vec![run(4, &[3], &[9])]);
    add_pack(&mut h, "On", "Shown", None, vec![run(4, &[3], &[9])]);
    h.get_by_label("Switched off");
    h.state_mut().project.set_pack_enabled(&off, false).unwrap();
    h.run_steps(3);
    h.get_by_label("Shown");
    assert!(h.query_by_label("Switched off").is_none());
    assert!(h.query_by_label("Elsewhere").is_none());
}

#[test]
fn bytes_that_differ_are_written_only_after_a_second_confirmation() {
    let mut h = harness();
    add_pack(&mut h, "P", "Immo", None, vec![run(4, &[1], &[9])]);
    h.get_by_label("bytes differ");
    click(&mut h, "Apply");
    assert_eq!(bytes(&h, 4..5), [3], "nothing is written by the first press");
    h.get_by_label("1 run");
    click(&mut h, "Cancel");
    assert!(h.query_by_label("Apply anyway").is_none());
    assert_eq!(bytes(&h, 4..5), [3]);

    click(&mut h, "Remove");
    click(&mut h, "Remove anyway");
    assert_eq!(bytes(&h, 4..5), [1]);
    h.state_mut().grid.undo();
    h.run_steps(3);
    click(&mut h, "Apply");
    click(&mut h, "Apply anyway");
    assert_eq!(bytes(&h, 4..5), [9]);
}

#[test]
fn a_waiting_confirmation_is_dropped_when_the_file_changes_or_the_window_closes() {
    let mut h = harness();
    add_pack(&mut h, "P", "Immo", None, vec![run(4, &[1], &[9])]);
    click(&mut h, "Apply");
    h.get_by_label("Apply anyway");
    write(&mut h, 30, &[7]);
    assert!(h.query_by_label("Apply anyway").is_none());
    assert_eq!(note(&h), "The patch or working file changed. Review the conflict again.");
    assert_eq!(bytes(&h, 4..5), [3]);

    click(&mut h, "Apply");
    click(&mut h, "Close window");
    assert!(!h.state().maps.patches_open);
    h.state_mut().maps.patches_open = true;
    h.run_steps(3);
    h.get_by_label("Apply");
    assert!(h.query_by_label("Apply anyway").is_none());
}

#[test]
fn a_patch_over_checksum_storage_is_refused_with_the_reason() {
    let mut h = harness();
    let mut file = ChecksumsFile::new();
    file.blocks.push(Block::new(
        "Block",
        Algorithm::MULTIPOINT,
        std::iter::once(0..8).collect(),
        Storage { offset: 12, order: Order::Little, with_complement: false },
    ));
    le_core::project::checksums::save(h.state().project.root(), &file).unwrap();
    add_pack(&mut h, "P", "Sum", None, vec![run(12, &[3], &[9])]);
    click(&mut h, "Apply");
    assert_eq!(bytes(&h, 12..13), [3]);
    assert_eq!(note(&h), "Patch blocked. A run overlaps checksum storage.");
    h.get_by_label("Patch blocked. A run overlaps checksum storage.");
}

#[test]
fn a_read_only_project_keeps_its_bytes() {
    let mut h = harness();
    add_pack(&mut h, "P", "Immo", None, vec![run(4, &[3], &[9])]);
    // A second opening of the same folder cannot take the lock.
    let second = Project::open(h.state().project.root()).unwrap();
    assert!(!second.is_writable());
    h.state_mut().project = second;
    h.run_steps(3);
    click(&mut h, "Apply");
    assert_eq!(bytes(&h, 4..5), [3]);
    assert!(note(&h).contains("writable memory"), "{}", note(&h));
}

#[test]
fn select_takes_the_hex_view_to_every_run_of_the_patch() {
    let mut h = harness();
    add_pack(&mut h, "P", "Immo", None, vec![run(20, &[3, 3], &[9, 9]), run(40, &[3], &[9])]);
    click(&mut h, "Select");
    assert_eq!(h.state().grid.target_ranges(), vec![20..22, 40..41]);
    assert_eq!(h.state().grid.cursor, 20);
}

#[test]
fn making_a_patch_needs_a_name_and_a_change() {
    let mut h = harness();
    assert!(disabled(&h, "Make patch"));
    h.state_mut().maps.patches.name = "   ".into();
    h.run_steps(3);
    assert!(disabled(&h, "Make patch"), "spaces are not a name");
    h.state_mut().maps.patches.name = "Nothing".into();
    h.run_steps(3);
    click(&mut h, "Make patch");
    assert_eq!(note(&h), "nothing there differs from the original");
    assert!(h.state().project.pack_list().next().is_none(), "no empty pack is left behind");
    assert_eq!(h.state().maps.patches.name, "Nothing", "the name is kept to try again");
}

#[test]
fn new_patches_go_into_one_pack_and_clear_the_name_for_the_next() {
    let mut h = harness();
    write(&mut h, 4, &[9, 9]);
    h.state_mut().maps.patches.name = " First ".into();
    h.run_steps(3);
    click(&mut h, "Make patch");
    assert_eq!(note(&h), format!("made patch First: 2 bytes in 1 run, in {NEW_PACK_NAME}"));
    assert!(h.state().maps.patches.name.is_empty());
    write(&mut h, 20, &[8]);
    h.state_mut().maps.patches.name = "Second".into();
    h.run_steps(3);
    click(&mut h, "Make patch");
    let made = patches(&h);
    assert_eq!(made.len(), 2);
    assert_eq!(made[0].0, made[1].0);
    assert_eq!(made[1].1.entries.len(), 2, "every change from the original, not only the latest");
}

#[test]
fn a_patch_can_be_limited_to_the_selected_bytes() {
    let mut h = harness();
    write(&mut h, 4, &[9]);
    write(&mut h, 40, &[9]);
    assert!(disabled(&h, "Only inside the selection"), "nothing is selected");
    h.state_mut().grid.select_ranges(std::iter::once(38..44).collect());
    h.state_mut().maps.patches.name = "Part".into();
    h.run_steps(3);
    click(&mut h, "Only inside the selection");
    click(&mut h, "Make patch");
    let made = patches(&h);
    assert_eq!(made[0].1.entries, vec![run(40, &[3], &[9])]);
}
