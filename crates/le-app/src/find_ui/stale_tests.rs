//! With Find open, everything that decides which maps count must show in the
//! hits on the next frame. These drive the whole editor with a real project, so
//! the change markers are the ones the editor really keeps.

use super::*;
use crate::EditorWindow;
use crate::tests::app;
use egui_kittest::Harness;
use le_core::DataMode;
use le_core::maps::{Origin, Pack};
use le_core::project::Project;

type App = Harness<'static, EditorWindow>;

const BYTE: u8 = 0x99;
const SPOTS: [usize; 3] = [0x100, 0x200, 0x300];

fn image() -> Vec<u8> {
    let mut bytes = vec![0u8; 4096];
    for at in SPOTS {
        bytes[at] = BYTE;
    }
    bytes
}

fn element(project: &Project, i: usize) -> String {
    project.manifest().elements[i].element_id.clone()
}

/// A pack with a one-byte map at each address.
fn pack(element: &str, at: &[usize]) -> Pack {
    let mut pack = Pack::new("Known", Origin::User);
    for &at in at {
        pack.maps.push(MapDef::new("Map", element, at as u64, 1, 1, DataMode::U8));
    }
    pack
}

fn search_inside_maps(find: &mut FindDialog) {
    find.open();
    find.set_text("99");
    find.map_where = MapWhere::Inside;
}

/// The editor with `project` open and Find searching for the byte inside maps.
fn editor(project: Project) -> App {
    let ctx = egui::Context::default();
    let mut a = app(&ctx);
    a.install_project(project, Instant::now(), None, None);
    search_inside_maps(&mut a.tools.find);
    let mut h = crate::test_harness()
        .with_size([1200.0, 900.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, a: &mut EditorWindow| a.frame(ui, None), a);
    crate::tests::settled(&mut h);
    h
}

fn project_at(dir: &std::path::Path, name: &str, mapped: &[usize]) -> (Project, Pack) {
    let mut p = Project::create(&dir.join(name), "Find", image()).unwrap();
    let known = pack(&element(&p, 0), mapped);
    p.save_pack(known.clone()).unwrap();
    (p, known)
}

/// The hits one frame later.
fn next_hits(h: &mut App) -> Vec<usize> {
    h.step();
    h.state().grid.hits().to_vec()
}

fn project(h: &mut App) -> &mut Project {
    h.state_mut().project.as_mut().unwrap()
}

#[test]
fn defining_hiding_and_replacing_maps_shows_on_the_next_frame() {
    let dir = tempfile::tempdir().unwrap();
    let (p, known) = project_at(dir.path(), "a.ltproj", &[0x100]);
    let mut h = editor(p);
    assert_eq!(next_hits(&mut h), [0x100]);

    let extra = pack(&element(project(&mut h), 0), &[0x200]);
    project(&mut h).save_pack(extra).unwrap();
    assert_eq!(next_hits(&mut h), [0x100, 0x200], "a map was defined");

    project(&mut h).set_pack_enabled(&known.pack_id, false).unwrap();
    assert_eq!(next_hits(&mut h), [0x200], "a pack was hidden");

    // Another project in the same window, with as many definition changes behind it.
    let (mut other, _) = project_at(dir.path(), "b.ltproj", &[0x300]);
    let empty = Pack::new("Empty", Origin::User);
    other.save_pack(empty.clone()).unwrap();
    other.set_pack_enabled(&empty.pack_id, false).unwrap();
    h.state_mut().install_project(other, Instant::now(), None, None);
    // A replaced image gets a new Find dialog, with nothing kept from the old one.
    assert!(!h.state().tools.find.open);
    search_inside_maps(&mut h.state_mut().tools.find);
    assert_eq!(next_hits(&mut h), [0x300], "the other project's maps");
}

#[test]
fn an_edit_shows_on_the_next_frame_while_only_changed_maps_count() {
    let dir = tempfile::tempdir().unwrap();
    let (p, _) = project_at(dir.path(), "a.ltproj", &SPOTS);
    let mut h = editor(p);
    h.state_mut().tools.find.changes = ChangeScope::Changed;
    assert_eq!(next_hits(&mut h), [0usize; 0]);

    // The same value written back to another place in a map is not a change; a new one is.
    assert!(h.state_mut().grid.image.write(0x200, &[BYTE, BYTE]));
    assert_eq!(next_hits(&mut h), [0usize; 0]);
    let mut pair = pack(&element(project(&mut h), 0), &[]);
    pair.maps.push(MapDef::new("Pair", &element(project(&mut h), 0), 0x300, 2, 1, DataMode::U8));
    project(&mut h).save_pack(pair).unwrap();
    assert!(h.state_mut().grid.image.write(0x301, &[1]));
    assert_eq!(next_hits(&mut h), [0x300], "a byte of the map changed");

    h.state_mut().tools.find.changes = ChangeScope::Unchanged;
    assert_eq!(next_hits(&mut h), [0x100, 0x200, 0x300], "the one-byte map at 0x300 is unchanged");
    assert!(h.state_mut().grid.image.write(0x301, &[0]));
    h.state_mut().tools.find.changes = ChangeScope::Changed;
    assert_eq!(next_hits(&mut h), [0usize; 0], "changed back");
}

#[test]
fn a_moved_original_shows_on_the_next_frame_while_only_changed_maps_count() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, _) = project_at(dir.path(), "a.ltproj", &[0x100]);
    let original = p.versions().original_version_id.clone();
    p.write(0, 0x100, &[1]).unwrap();
    let saved = p.save_version(Default::default()).unwrap();
    p.write(0, 0x100, &[BYTE]).unwrap();
    let mut h = editor(p);
    h.state_mut().tools.find.changes = ChangeScope::Changed;
    assert_eq!(next_hits(&mut h), [0usize; 0]);

    // The bytes on screen stay as they are; only what they are compared with moves.
    project(&mut h).set_original(&saved).unwrap();
    assert_eq!(next_hits(&mut h), [0x100]);
    project(&mut h).set_original(&original).unwrap();
    assert_eq!(next_hits(&mut h), [0usize; 0]);
}

#[test]
fn switching_memory_and_scope_options_shows_on_the_next_frame() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = crate::maps_ui::two_elements(&dir.path().join("dual.ltproj"), &image());
    let first = pack(&element(&p, 0), &[0x100, 0x200]);
    p.save_pack(first.clone()).unwrap();
    p.save_pack(pack("second", &[0x300])).unwrap();
    let mut h = editor(p);
    assert_eq!(next_hits(&mut h), [0x100, 0x200]);

    h.state_mut().tools.find.map_where = MapWhere::Outside;
    assert_eq!(next_hits(&mut h), [0x300]);
    h.state_mut().tools.find.map_where = MapWhere::Inside;
    assert_eq!(next_hits(&mut h), [0x100, 0x200]);

    h.state_mut().tools.find.only_open = true;
    assert_eq!(next_hits(&mut h), [0usize; 0], "no map is open");
    let (first_map, second_map) = (first.maps[0].map_id.clone(), first.maps[1].map_id.clone());
    h.state_mut().maps.open_window(&first.pack_id, &first_map);
    assert_eq!(next_hits(&mut h), [0x100]);
    h.state_mut().maps.open_window(&first.pack_id, &second_map);
    assert_eq!(next_hits(&mut h), [0x100, 0x200]);
    let ctx = h.ctx.clone();
    h.state_mut().maps.close_editor_maps(&ctx);
    assert_eq!(next_hits(&mut h), [0usize; 0], "the maps were closed");
    h.state_mut().tools.find.only_open = false;
    assert_eq!(next_hits(&mut h), [0x100, 0x200]);

    assert!(h.state_mut().switch_element(1));
    assert!(!h.state().tools.find.open, "a new image gets a new Find dialog");
    search_inside_maps(&mut h.state_mut().tools.find);
    assert_eq!(next_hits(&mut h), [0x300], "the other memory's maps");
}

#[test]
fn every_memory_follows_its_own_maps_and_changes() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = crate::maps_ui::two_elements(&dir.path().join("dual.ltproj"), &image());
    p.save_pack(pack(&element(&p, 0), &[0x100])).unwrap();
    let mut h = editor(p);
    h.state_mut().tools.find.element_scope = ElementScope::All;
    let there = |h: &mut App| {
        h.step();
        h.state().tools.find.elsewhere.iter().flat_map(|m| m.offsets.clone()).collect::<Vec<_>>()
    };
    assert_eq!(there(&mut h), [0usize; 0]);

    project(&mut h).save_pack(pack("second", &[0x200, 0x300])).unwrap();
    assert_eq!(there(&mut h), [0x200, 0x300], "maps were defined in the other memory");

    h.state_mut().tools.find.changes = ChangeScope::Changed;
    assert_eq!(there(&mut h), [0usize; 0]);
    // As another window of the same project would: nothing on screen here moves.
    let mut wide = pack("second", &[]);
    wide.maps.push(MapDef::new("Pair", "second", 0x300, 2, 1, DataMode::U8));
    project(&mut h).save_pack(wide).unwrap();
    assert_eq!(there(&mut h), [0usize; 0]);
    project(&mut h).write(1, 0x301, &[1]).unwrap();
    assert_eq!(there(&mut h), [0x300], "the other memory's bytes changed");
    project(&mut h).write(1, 0x301, &[0]).unwrap();
    assert_eq!(there(&mut h), [0usize; 0]);
}

/// How often a memory's maps are collected over one frame that follows a
/// change of the options and four where nothing changes.
fn builds_over_five_frames(h: &mut App, change: impl FnOnce(&mut FindDialog)) -> usize {
    let before = h.state().tools.find.scope_builds();
    change(&mut h.state_mut().tools.find);
    for _ in 0..5 {
        h.step();
    }
    h.state().tools.find.scope_builds() - before
}

#[test]
fn the_maps_are_collected_once_not_every_frame() {
    let dir = tempfile::tempdir().unwrap();
    let (p, _) = project_at(dir.path(), "a.ltproj", &SPOTS);
    let mut h = editor(p);
    assert_eq!(builds_over_five_frames(&mut h, |_| {}), 0);
    assert_eq!(builds_over_five_frames(&mut h, |f| f.changes = ChangeScope::Changed), 1);
    assert_eq!(builds_over_five_frames(&mut h, |f| f.only_open = true), 1);
    assert_eq!(builds_over_five_frames(&mut h, |f| f.map_where = MapWhere::Outside), 1);
    assert_eq!(builds_over_five_frames(&mut h, |f| f.map_where = MapWhere::Anywhere), 0);
}

#[test]
fn another_memorys_changed_maps_are_collected_every_frame() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = crate::maps_ui::two_elements(&dir.path().join("dual.ltproj"), &image());
    p.save_pack(pack(&element(&p, 0), &[0x100])).unwrap();
    p.save_pack(pack("second", &[0x200])).unwrap();
    let mut h = editor(p);
    assert_eq!(builds_over_five_frames(&mut h, |f| f.element_scope = ElementScope::All), 1, "only the other memory's");
    assert_eq!(builds_over_five_frames(&mut h, |_| {}), 0);
    // Nothing says when its bytes change, so its list cannot be kept.
    assert_eq!(builds_over_five_frames(&mut h, |f| f.changes = ChangeScope::Changed), 1 + 5);
}
