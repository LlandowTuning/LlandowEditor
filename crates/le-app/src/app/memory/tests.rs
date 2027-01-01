use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use le_core::checksum::{Algorithm, Block, ChecksumsFile, Order, Storage};
use le_core::maps::{MapDef, Origin, Pack};
#[test]
fn mirror_uses_local_offsets_and_rechecks_both_memories_and_storage() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = crate::maps_ui::two_elements(&dir.path().join("dual.ltproj"), &[1; 64]);
    let registry = Registry::default();
    let first = p.active_element().element_id.clone();
    let rule =
        Rule { name: "pair".into(), from: End { element: first, offset: 12 }, to: End { element: "second".into(), offset: 12 }, length: 4 };
    let empty = Rules::read(&p).unwrap();
    let saved = Rules { schema_version: 1, rules: vec![rule.clone()] };
    saved.save(&p, &empty).unwrap();
    assert_eq!(Rules::read(&p).unwrap(), saved);
    assert!(empty.save(&p, &empty).is_err());
    let mut inspector = Inspector::default();
    let mut grid = crate::app::session::project_grid(&p, 1.);
    assert!(inspector.observe(&p, &grid).findings.is_empty());
    let mut output = grid.image.data().to_vec();
    output[13] = 7;
    let review = le_core::preflight::review(&p, &output).unwrap();
    assert_eq!(review.findings[&Finding::MirrorDivergence].examples[0].0, Some(13));
    assert_eq!(grid.image.data()[13], 1);
    grid.commit(Proposal {
        label: "Change".into(),
        patches: vec![Patch { offset: 13, before: vec![1], after: vec![7] }],
        cells: 1,
        clamped: 0,
        merge_key: None,
    });
    assert_eq!(inspector.observe(&p, &grid).findings[&Finding::MirrorDivergence].count, 1);
    grid.undo();
    assert!(inspector.observe(&p, &grid).findings.is_empty());
    p.write(0, 12, &[42]).unwrap();
    let old = crate::app::session::project_grid(&p, 1.);
    let window = Inspector { mirrors: true, review: Some(rule.review(&p, &old, &registry).unwrap()), ..Default::default() };
    let pending = window.pending_rule();
    p.set_active_index(1);
    let mut g = crate::app::session::project_grid(&p, 1.);
    let mut fresh = Inspector::default();
    fresh.reopen(pending, &p, &g, &registry);
    assert_eq!(fresh.observe(&p, &g).findings[&Finding::MirrorDivergence].examples[0].0, Some(12));
    assert_eq!(fresh.form.value(&p).unwrap(), rule);
    assert_eq!(fresh.review.as_ref().unwrap().target, 1);
    assert_eq!(g.image.data(), &[1; 64]);
    let stale = rule.review(&p, &g, &registry).unwrap();
    p.write(0, 12, &[43]).unwrap();
    assert!(stale.apply(&p, &mut g, &registry).is_err());
    let review = rule.review(&p, &g, &registry).unwrap();
    assert_eq!(review.count, 1);
    review.apply(&p, &mut g, &registry).unwrap();
    assert_eq!(&g.image.data()[11..14], &[1, 43, 1]);
    g.undo();
    assert_eq!(g.image.data(), &[1; 64]);
    let invalid = Rule { length: 60, ..rule.clone() };
    assert!(invalid.review(&p, &g, &registry).is_err());
    let overlap = Rule { from: rule.to.clone(), ..rule.clone() };
    assert!(overlap.review(&p, &g, &registry).is_err());
    let preview = rule.review(&p, &g, &registry).unwrap();
    let mut file = ChecksumsFile::new();
    file.blocks.push(Block::new(
        "Block",
        Algorithm::MULTIPOINT,
        std::iter::once(0..8).collect(),
        Storage { offset: 12, order: Order::Little, with_complement: false },
    ));
    le_core::project::checksums::save(p.root(), &file).unwrap();
    assert!(preview.apply(&p, &mut g, &registry).is_err());
    assert_eq!(g.image.data(), &[1; 64]);
}

struct State {
    project: Project,
    grid: HexGrid,
    inspector: Inspector,
    jump: Option<(usize, usize)>,
    dir: tempfile::TempDir,
}

/// Two memories of 64 ones; byte 13 of the second differs.
fn state() -> State {
    let dir = tempfile::tempdir().unwrap();
    let mut project = crate::maps_ui::two_elements(&dir.path().join("dual.ltproj"), &[1; 64]);
    project.write(1, 13, &[7]).unwrap();
    let grid = crate::app::session::project_grid(&project, 1.);
    State { project, grid, inspector: Inspector::default(), jump: None, dir }
}

/// The explorer on its mirror tab.
fn mirrors_window(s: State) -> Harness<'static, State> {
    let mut h = window(s);
    let s = h.state_mut();
    s.inspector.open_mirrors(&s.project, &s.grid);
    h.run_steps(3);
    h
}

fn window(s: State) -> Harness<'static, State> {
    let registry = Registry::default();
    let mut h = crate::test_harness().with_size([1200., 900.]).with_context_setup(crate::theme::apply).build_ui_state(
        move |ui, s: &mut State| {
            if let Some(jump) = s.inspector.show(ui.ctx(), &s.project, &mut s.grid, &registry) {
                s.jump = Some(jump);
            }
        },
        s,
    );
    h.run_steps(3);
    h
}

fn pair(s: &State, name: &str, from: usize, to: usize) -> Rule {
    let element = s.project.manifest().elements[0].element_id.clone();
    Rule { name: name.into(), from: End { element, offset: from }, to: End { element: "second".into(), offset: to }, length: 4 }
}

fn keep(s: &State, rules: Vec<Rule>) {
    let before = Rules::read(&s.project).unwrap();
    Rules { schema_version: 1, rules }.save(&s.project, &before).unwrap();
}

fn click(h: &mut Harness<'static, State>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

/// Fill the form as the user would and press `button`.
fn submit(h: &mut Harness<'static, State>, rule: &Rule, button: &str) {
    let s = h.state_mut();
    s.inspector.form = Form::for_rule(&s.project, rule).unwrap();
    h.run_steps(1);
    click(h, button);
}

fn saved(h: &Harness<'_, State>) -> Vec<String> {
    Rules::read(&h.state().project).unwrap().rules.into_iter().map(|r| r.name).collect()
}

fn disabled(h: &Harness<'static, State>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn a_new_pair_starts_at_the_cursor_and_typed_values_survive_reopening() {
    let mut s = state();
    s.grid.jump(0x21);
    s.inspector.open_mirrors(&s.project, &s.grid);
    let form = &s.inspector.form;
    assert_eq!((form.from, form.to, form.src.as_str(), form.dst.as_str(), form.len.as_str()), (0, 0, "21", "0", "10"));
    s.inspector.form.name = "half typed".into();
    s.inspector.open_mirrors(&s.project, &s.grid);
    assert_eq!(s.inspector.form.name, "half typed");
    // Closed, or showing the other tab, it starts again.
    s.inspector.open = false;
    s.inspector.open_mirrors(&s.project, &s.grid);
    assert!(s.inspector.form.name.is_empty());
}

#[test]
fn a_pair_needs_a_name_and_hex_numbers() {
    let s = state();
    let good = || Form { name: " pair ".into(), from: 0, to: 1, src: "0x1F".into(), dst: " a ".into(), len: "10".into() };
    let rule = good().value(&s.project).unwrap();
    assert_eq!((rule.name.as_str(), rule.from.offset, rule.to.offset, rule.length), ("pair", 0x1F, 10, 16));
    assert_eq!(rule.to.element, "second");
    assert!(Form { name: "n".repeat(128), ..good() }.value(&s.project).is_ok());
    for name in ["  ".to_owned(), "n".repeat(129)] {
        assert!(Form { name, ..good() }.value(&s.project).unwrap_err().contains("name"));
    }
    for bad in [Form { src: "g".into(), ..good() }, Form { dst: "-1".into(), ..good() }, Form { len: String::new(), ..good() }] {
        assert_eq!(bad.value(&s.project).unwrap_err(), "Enter offsets and length in hex.");
    }
    assert_eq!(Form { to: 2, ..good() }.value(&s.project).unwrap_err(), "Select a memory.");
}

#[test]
fn a_pack_offers_region_shortcuts_only_when_its_memory_is_clear() {
    let s = state();
    let dir = tempfile::tempdir().unwrap();
    let single = Project::create(&dir.path().join("one.ltproj"), "One", vec![0; 16]).unwrap();
    let mut pack = Pack::new("P", Origin::User);
    assert_eq!(region_owner(&single, &pack), Some(single.active_element().element_id.as_str()));
    assert_eq!(region_owner(&s.project, &pack), None, "two memories and nothing to tell them apart");
    pack.maps.push(MapDef::new("A", "second", 0, 1, 1, le_core::DataMode::U8));
    assert_eq!(region_owner(&s.project, &pack), Some("second"));
    pack.maps.push(MapDef::new("B", "other", 0, 1, 1, le_core::DataMode::U8));
    assert_eq!(region_owner(&s.project, &pack), None);
}

#[test]
fn a_pair_is_kept_only_by_save_and_each_name_once() {
    let s = state();
    let first = pair(&s, "Pair", 12, 12);
    let second = pair(&s, "PAIR", 20, 20);
    let mut h = mirrors_window(s);
    submit(&mut h, &first, "Preview pair");
    h.get_by_label_contains("1 difference of 4 bytes");
    assert!(saved(&h).is_empty());
    submit(&mut h, &first, "Save pair");
    assert_eq!(saved(&h), ["Pair"]);
    h.get_by_label("Pair");
    submit(&mut h, &second, "Save pair");
    assert_eq!(saved(&h), ["Pair"]);
    h.get_by_label("Choose a unique mirror name.");
    assert!(h.state().inspector.review.is_none());
}

#[test]
fn a_pair_that_cannot_be_compared_is_refused_with_the_reason() {
    let s = state();
    let mut overlap = pair(&s, "Overlap", 12, 14);
    overlap.to.element = overlap.from.element.clone();
    let mut h = mirrors_window(s);
    submit(&mut h, &overlap, "Save pair");
    h.get_by_label("Overlapping mirror ranges are not allowed.");
    assert!(saved(&h).is_empty());
    h.state_mut().inspector.form.len = "41".into();
    h.run_steps(1);
    click(&mut h, "Preview pair");
    h.get_by_label("Range exceeds its memory.");
}

#[test]
fn saved_pairs_are_checked_together_and_removed_one_at_a_time() {
    let s = state();
    let mut long = pair(&s, "Too long", 0, 0);
    long.length = 100;
    keep(&s, vec![pair(&s, "Differs", 12, 12), long]);
    let mut h = mirrors_window(s);
    click(&mut h, "Check all pairs");
    h.get_by_label("Differs · 1 differing byte\nToo long · Range exceeds its memory.");
    h.get_all_by_label("Remove").next().unwrap().click();
    h.run_steps(3);
    assert_eq!(saved(&h), ["Too long"]);
    assert!(h.state().inspector.note.is_empty(), "the old check result goes with it");
}

#[test]
fn a_difference_is_copied_only_from_the_destination_memory() {
    let s = state();
    let rule = pair(&s, "Pair", 12, 12);
    keep(&s, vec![rule]);
    let mut h = mirrors_window(s);
    click(&mut h, "Review");
    assert!(h.query_by_label_contains("Copy 1 difference").is_none());
    click(&mut h, "Open destination for a fresh review");
    assert_eq!(h.state().jump, Some((1, 12)));

    // What the app does with that answer.
    let s = h.state_mut();
    let pending = s.inspector.pending_rule();
    s.project.set_active_index(1);
    s.grid = crate::app::session::project_grid(&s.project, 1.);
    s.inspector.reopen(pending, &s.project, &s.grid, &Registry::default());
    h.run_steps(3);
    click(&mut h, "Copy 1 difference to second");
    assert_eq!(&h.state().grid.image.data()[12..16], &[1, 1, 1, 1]);
    h.get_by_label("Copied as one edit. Use Undo to revert.");
    h.state_mut().grid.undo();
    assert_eq!(h.state().grid.image.data()[13], 7);
}

#[test]
fn a_review_can_be_discarded_and_matching_ranges_offer_nothing_to_copy() {
    let mut s = state();
    s.project.set_active_index(1);
    s.grid = crate::app::session::project_grid(&s.project, 1.);
    keep(&s, vec![pair(&s, "Differs", 12, 12), pair(&s, "Same", 20, 20)]);
    let mut h = mirrors_window(s);
    h.get_all_by_label("Review").next().unwrap().click();
    h.run_steps(3);
    click(&mut h, "Discard review");
    assert!(h.state().inspector.review.is_none());
    h.get_all_by_label("Review").nth(1).unwrap().click();
    h.run_steps(3);
    h.get_by_label_contains("0 differences of 4 bytes");
    assert!(h.query_by_label("Discard review").is_none());
    assert!(h.query_by_label_contains("Copy 0").is_none());
}

#[test]
fn a_review_with_nothing_to_copy_or_in_the_wrong_memory_does_not_apply() {
    let mut s = state();
    let registry = Registry::default();
    let same = pair(&s, "Same", 20, 20).review(&s.project, &s.grid, &registry).unwrap();
    let differs = pair(&s, "Differs", 12, 12).review(&s.project, &s.grid, &registry).unwrap();
    for review in [same, differs] {
        let e = review.apply(&s.project, &mut s.grid, &registry).unwrap_err();
        assert_eq!(e, "Choose the writable destination memory first.");
    }
    assert!(!s.grid.changes.can_undo());
}

#[test]
fn a_read_only_project_can_review_pairs_but_not_change_them() {
    let mut s = state();
    keep(&s, vec![pair(&s, "Pair", 12, 12)]);
    let second = Project::open(&s.dir.path().join("dual.ltproj")).unwrap();
    assert!(!second.is_writable());
    let lock = std::mem::replace(&mut s.project, second);
    let mut h = mirrors_window(s);
    assert!(disabled(&h, "Save pair") && disabled(&h, "Remove"));
    click(&mut h, "Review");
    h.get_by_label_contains("of 4 bytes");
    drop(lock);
}

#[test]
fn an_unreadable_pair_list_is_reported_and_left_as_it_is() {
    let s = state();
    let file = s.project.root().join(mirrors::FILE);
    std::fs::write(&file, b"{").unwrap();
    let h = mirrors_window(s);
    assert!(h.state().inspector.rules.is_none());
    assert!(!h.state().inspector.note.is_empty());
    assert!(h.query_by_label("Save pair").is_none());
    assert_eq!(std::fs::read(&file).unwrap(), b"{");
}

#[test]
fn closing_the_explorer_forgets_the_review() {
    let s = state();
    keep(&s, vec![pair(&s, "Pair", 12, 12)]);
    let mut h = mirrors_window(s);
    click(&mut h, "Review");
    assert!(h.state().inspector.pending_rule().is_some());
    click(&mut h, "Close window");
    let inspector = &h.state().inspector;
    assert!(!inspector.open && inspector.review.is_none() && inspector.rules.is_none());
}

#[test]
fn any_memory_row_opens_that_memory_at_that_offset() {
    let mut s = state();
    s.inspector.open = true;
    let mut h = window(s);
    h.get_all_by_label_contains("00000010").nth(1).unwrap().click();
    h.run_steps(3);
    assert_eq!(h.state().jump, Some((1, 0x10)));
    h.get_all_by_label_contains("00000030").next().unwrap().click();
    h.run_steps(3);
    assert_eq!(h.state().jump, Some((0, 0x30)));
}

/// The toolbar's mirror warning, on its own.
fn status(s: State) -> Harness<'static, State> {
    let mut h = crate::test_harness()
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, s: &mut State| s.inspector.status(ui, &s.project, &s.grid), s);
    h.run_steps(3);
    h
}

#[test]
fn the_toolbar_warns_of_differing_mirrors_and_opens_their_tab() {
    let h = status(state());
    assert!(h.query_by_label_contains("Mirrors").is_none(), "no pairs, no warning");
    let s = state();
    keep(&s, vec![pair(&s, "Pair", 12, 12)]);
    let mut h = status(s);
    click(&mut h, "Mirrors differ (1)");
    let inspector = &h.state().inspector;
    assert!(inspector.open && inspector.mirrors && inspector.rules.is_some());
}

#[test]
fn the_toolbar_says_when_mirrors_could_not_be_checked() {
    let s = state();
    std::fs::write(s.project.root().join(mirrors::FILE), b"{").unwrap();
    let h = status(s);
    h.get_by_label("Mirrors unchecked");
}
