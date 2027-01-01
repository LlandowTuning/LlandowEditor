use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use le_core::DataMode;
use le_core::edit::History;

/// The maps view, and side B's bytes with their own undo history, as the
/// compare workspace would hold them.
struct State {
    cm: CompareMaps,
    b_image: Image,
    b_history: History,
    a_writes: usize,
    imports: Vec<Vec<TickedMap>>,
}

fn harness(cm: CompareMaps) -> Harness<'static, State> {
    let b_image = Image::with_baseline(
        cm.sides.b.reference.as_deref().cloned().unwrap_or_else(|| cm.sides.b.bytes.to_vec()),
        cm.sides.b.bytes.to_vec(),
    )
    .unwrap();
    let state = State { cm, b_image, b_history: History::default(), a_writes: 0, imports: Vec::new() };
    crate::test_harness()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(crate::theme::apply)
        .build_ui_state(
            |ui, s: &mut State| {
                for e in s.cm.show(ui.ctx()) {
                    match e {
                        Effect::Write(w) if w.to == Which::B => {
                            let p = w.proposal(&s.b_image).expect("a proposal for B");
                            s.b_history.apply(&mut s.b_image, p);
                            s.cm.set_bytes(Which::B, Arc::new(s.b_image.data().to_vec()));
                        }
                        Effect::Write(_) => s.a_writes += 1,
                        Effect::Import(m, _) => s.imports.push(m),
                        Effect::Alignment(_) => {}
                    }
                }
            },
            state,
        )
}

/// Double-click the widget labelled `label`, half a second after any
/// earlier click (or egui counts a triple click).
fn double_click(h: &mut Harness<'static, State>, label: &str) {
    for _ in 0..30 {
        h.step();
    }
    let at = h.get_by_label(label).rect().center();
    for _ in 0..2 {
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
        h.step();
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        });
        h.step();
    }
    h.run();
}

fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

/// A folder for one test, removed when dropped.
struct Temp(std::path::PathBuf);

impl Temp {
    fn new() -> Temp {
        let dir = std::env::temp_dir().join(format!("lt-compare-maps-{}", le_core::maps::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn side_of(p: &Project, read_only: bool) -> SideInput {
    let (maps, packs) = enabled_maps_and_packs_for(p, p.active_index());
    let mut side = SideInput::new(p.manifest().name.clone(), maps, p.working(0).unwrap().to_vec())
        .with_reference("Original", p.original(0).unwrap().to_vec())
        .read_only(read_only);
    side.pack_ids = Arc::new(packs);
    side.element_id = p.active_element().element_id.clone();
    side
}

/// The files these tests read are your own: each is named by an environment
/// variable, and the test skips when it is not set (nothing private is in the
/// repository). Here, a Volvo ME7 file and its native map definition.
const PRIVATE_DATA: &str = "set LLANDOWEDITOR_TEST_ME7_BIN and LLANDOWEDITOR_TEST_ME7_LTDEF to run it";

fn private_file(var: &str) -> std::io::Result<Vec<u8>> {
    std::fs::read(std::env::var_os(var).ok_or_else(|| std::io::Error::other(format!("{var} is not set")))?)
}
const SHIFT: i64 = 0x800;

/// Side A: the Volvo ME7 file with its native map list, five maps changed
/// by one step in the working copy. Side B: the same file 0x800 bytes
/// further on (noise in front), in its own project with no maps; in its
/// working copy the first tuned map already holds A's values and one map A
/// did not touch is changed. Returns the projects, the tuned maps and the
/// map changed only in B.
fn real_pair(tmp: &Temp) -> Option<(Project, Project, Vec<usize>, usize)> {
    let bin = private_file("LLANDOWEDITOR_TEST_ME7_BIN").ok()?;
    let definition = private_file("LLANDOWEDITOR_TEST_ME7_LTDEF").ok()?;
    let mut a = Project::create(&tmp.0.join("donor.ltproj"), "donor", bin.clone()).unwrap();
    let elements = le_core::ltdef::ElementInfo::of(a.manifest());
    let result = le_core::ltdef::read(&definition, &elements, Some(&bin)).unwrap();
    assert!(!matches!(result.placement.fit, le_core::ltdef::Fit::Different(_)));
    assert!(result.imported.skipped.is_empty());
    a.save_pack(result.imported.pack).unwrap();
    let maps = enabled_maps(&a);
    let plain = |m: &MapDef| m.bits.is_none() && m.cells() >= 8 && m.cell_stride == 0 && m.row_stride == 0 && !m.storage.is_float();
    // Five maps of at least 8 cells, well apart: every cell's lowest byte goes up by one.
    let tuned: Vec<usize> = (0..maps.len()).filter(|&i| plain(&maps[i])).step_by(41).take(5).collect();
    assert_eq!(tuned.len(), 5);
    for &i in &tuned {
        let m = &maps[i];
        for r in 0..m.rows as usize {
            for c in 0..m.columns as usize {
                let at = m.cell_offset(r, c);
                let low = if m.storage.is_hilo() { at + m.storage.width() - 1 } else { at };
                let v = bin[low].wrapping_add(1);
                a.write(0, low as u64, &[v]).unwrap();
            }
        }
    }
    let mut shifted = noise(SHIFT as usize, 7);
    shifted.extend_from_slice(&bin);
    let mut b = Project::create(&tmp.0.join("recipient.ltproj"), "recipient", shifted).unwrap();
    // B already has the first tuned map's new values.
    let m0 = &maps[tuned[0]];
    let range = m0.extent();
    let a_now = a.working(0).unwrap()[range.clone()].to_vec();
    b.write(0, range.start as u64 + SHIFT as u64, &a_now).unwrap();
    // And one map A did not touch is changed in B.
    let other = (0..maps.len()).find(|&i| !tuned.contains(&i) && plain(&maps[i]) && maps[i].address > m0.address + 0x400).unwrap();
    let at = maps[other].address as usize + SHIFT as usize;
    let v = b.working(0).unwrap()[at] ^ 0x10;
    b.write(0, at as u64, &[v]).unwrap();
    Some((a, b, tuned, other))
}

#[test]
fn changed_maps_are_listed_found_at_the_offset_and_copied_as_one_undo_step() {
    let tmp = Temp::new();
    let Some((a, b, tuned, other)) = real_pair(&tmp) else {
        eprintln!("skipped: {PRIVATE_DATA}");
        return;
    };
    let sides = Sides { a: side_of(&a, false), b: side_of(&b, false) };
    let maps = sides.a.maps.clone();
    let mut cm = CompareMaps::open(sides, Alignment { offset: SHIFT });
    cm.match_fixture();
    let mut h = harness(cm);
    h.run();
    h.run();

    // Maps sharing bytes with `of` (the map list has a few that overlap).
    let touching = |of: &[usize]| -> Vec<usize> {
        let mut v: Vec<usize> =
            (0..maps.len()).filter(|&i| of.iter().any(|&t| le_core::maps::overlap(&maps[i], &maps[t]).is_some())).collect();
        v.sort();
        v
    };
    // "Changed in A" (the default): the five tuned maps (and any map
    // sharing their bytes), each found where the offset puts it.
    {
        let s = h.state_mut();
        assert_eq!(s.cm.filter, Filter::ChangedInA);
        let shown = s.cm.shown_donors();
        let mut listed: Vec<usize> = shown.iter().map(|&i| s.cm.rows[i].row.a).collect();
        listed.sort();
        let near = touching(&tuned);
        assert!(tuned.iter().all(|t| listed.contains(t)), "every tuned map is listed");
        assert!(listed.iter().all(|i| near.contains(i)), "only those maps (and maps sharing their bytes) are listed");
        for &i in &shown {
            let r = &s.cm.rows[i];
            if !tuned.contains(&r.row.a) {
                continue;
            }
            let m = &maps[r.row.a];
            assert!(r.found(), "{} found", m.name);
            assert_eq!(r.row.b.unwrap().address, m.address + SHIFT as u64, "{} at the offset", m.name);
            assert!(r.matched.same_structure);
            if r.row.a == tuned[0] {
                assert_eq!(r.row.b_equals_a, Some(true), "B already has the first tuned map");
            } else {
                assert_eq!(r.row.b_equals_a_ref, Some(true), "{}: the change applies cleanly", m.name);
                assert_eq!(r.row.b_equals_a, Some(false));
                assert!(r.row.max_abs_delta.unwrap() > 0.0);
            }
        }
    }
    for &i in &tuned {
        h.get_by_label(&maps[i].name);
    }

    // "Different between sides": the four tuned maps B lacks, and the one B changed.
    h.get_by_label_contains("Different between sides (").click();
    h.run();
    {
        let s = h.state_mut();
        assert_eq!(s.cm.filter, Filter::DifferentBetweenSides);
        let mut listed: Vec<usize> = s.cm.shown_donors().into_iter().map(|i| s.cm.rows[i].row.a).collect();
        listed.sort();
        let mut changed: Vec<usize> = tuned[1..].to_vec();
        changed.push(other);
        for i in &changed {
            assert!(listed.contains(i), "{} differs between the sides", maps[*i].name);
        }
        assert!(!listed.contains(&tuned[0]), "B already has the first tuned map");
        let near = touching(&changed);
        assert!(listed.iter().all(|i| near.contains(i)), "only those maps (and maps sharing their bytes) differ");
    }
    // A-only excludes unresolved matches.
    h.get_by_label_contains("A only (").click();
    h.run();
    {
        let s = h.state_mut();
        let shown = s.cm.shown_donors();
        assert!(shown.iter().all(|&i| s.cm.rows[i].row.is_not_found()));
        assert_eq!(shown.len(), s.cm.rows.iter().filter(|r| r.row.is_not_found()).count());
        assert!(shown.len() * 4 < s.cm.rows.len(), "most maps are found: {} not of {}", shown.len(), s.cm.rows.len());
    }
    // Search narrows the list.
    h.get_by_label_contains("Changed in A (").click();
    h.run();
    let name = maps[tuned[2]].name.clone();
    {
        let s = h.state_mut();
        s.cm.search = name.clone();
        let shown = s.cm.shown_donors();
        assert!(shown.iter().any(|&i| s.cm.rows[i].row.a == tuned[2]));
        assert!(shown.len() < tuned.len());
        s.cm.search.clear();
    }
    h.run();

    // Double-click the map: the two-sided window opens.
    let target = tuned[1];
    let name = maps[target].name.clone();
    double_click(&mut h, &name);
    h.run();
    assert_eq!(h.state().cm.windows.len(), 1, "the two-sided window is open");
    assert_eq!(h.state().cm.windows[0].key, h.state().cm.sides.a.key(target));
    h.get_by_label("Side A table");
    h.get_by_label("Side B table");

    // "Use A's values": one undo step on B, after which B holds A's values.
    let m = maps[target].clone();
    let bm = compare::moved(&m, SHIFT).unwrap();
    let a_vals = compare::map_values(&m, a.working(0).unwrap(), 0);
    let b_before = compare::map_values(&bm, h.state().b_image.data(), 0);
    assert_ne!(a_vals, b_before);
    h.get_by_label("Use A's values").click();
    h.step(); // the rows are worked out again in the background now
    {
        let s = h.state_mut();
        assert_eq!(s.b_history.len(), 1, "one undo step on B");
        assert_eq!(s.a_writes, 0);
        assert_eq!(compare::map_values(&bm, s.b_image.data(), 0), a_vals);
        s.cm.match_fixture();
        let r = s.cm.rows.iter().find(|r| r.row.a == target).unwrap();
        assert_eq!(r.row.b_equals_a, Some(true), "the rows were worked out again with B's new bytes");
        // Undo puts B back.
        s.b_history.undo(&mut s.b_image).unwrap();
        assert_eq!(compare::map_values(&bm, s.b_image.data(), 0), b_before);
    }
}

/// 256 KiB of noise; side B is the same 0x100 bytes on. `n` maps of 4×4
/// bytes on A, the first changed; B with no maps of its own.
fn synthetic(n: usize, b_read_only: bool) -> (Sides, Vec<MapDef>) {
    let a_bytes = noise(0x40000, 3);
    let maps: Vec<MapDef> = (0..n)
        .map(|i| {
            let mut m = MapDef::new(&format!("Map {i}"), "e", 0x1000 + i as u64 * 0x40, 4, 4, DataMode::U8);
            m.unit = "Nm".into();
            m
        })
        .collect();
    let mut a_cur = a_bytes.clone();
    a_cur[maps[0].address as usize] ^= 1;
    let mut b = vec![0u8; 0x100];
    b.extend_from_slice(&a_bytes);
    let sides = Sides {
        a: SideInput::new("A", maps.clone(), a_cur).with_reference("Original", a_bytes),
        b: SideInput::new("B", Vec::new(), b.clone()).with_reference("Original", b).read_only(b_read_only),
    };
    (sides, maps)
}

#[test]
fn duplicate_map_ids_keep_ticks_windows_and_choices_with_their_own_packs() {
    use le_core::maps::{Origin, Pack};
    let temp = Temp::new();
    let mut p = Project::create(&temp.0.join("donor.ltproj"), "Donor", vec![0; 64]).unwrap();
    let first = MapDef::new("One", &p.active_element().element_id, 0, 2, 2, DataMode::U8);
    let mut second = first.clone();
    second.name = "Two".into();
    second.address = 16;
    for map in [first, second.clone()] {
        let mut pack = Pack::new(&map.name, Origin::User);
        pack.maps.push(map);
        p.save_pack(pack).unwrap();
    }
    let a = side_of(&p, false);
    let b = SideInput::new("B", a.maps.to_vec(), vec![0; 64]).with_reference("Original", vec![0; 64]);
    let mut cm = CompareMaps::open(Sides { a, b }, Alignment { offset: 0 });
    cm.wait();
    assert_ne!(cm.rows[0].key, cm.rows[1].key);
    cm.set_ticked(1, true);
    cm.open_window(0);
    cm.open_window(1);
    assert_eq!(cm.windows.len(), 2);
    assert_eq!(cm.windows[1].key, cm.rows[1].key);
    cm.pick(1, BPlace { map: Some(1), address: 16 });
    cm.set_bytes(Which::B, Arc::new(vec![1; 64]));
    cm.wait();
    assert!(!cm.rows[0].picked);
    assert!(cm.rows[1].picked);
    cm.send_to_import();
    let Some(Effect::Import(sent, revision)) = cm.effects.pop() else { panic!("missing import") };
    assert_eq!(revision, cm.pairing_revision);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].a, 1);
    assert_eq!(sent[0].a_map.address, second.address);
    assert_eq!(sent[0].b_map.as_ref().unwrap().address, second.address);
}

#[test]
fn duplicate_ids_cannot_silently_pick_the_first_recipient() {
    let (mut sides, mut defs) = synthetic(2, false);
    defs[1].map_id = defs[0].map_id.clone();
    sides.a.maps = Arc::new(defs.clone());
    sides.b.maps = Arc::new(defs);
    sides.a.pack_ids = Arc::new(vec!["first".into(), "second".into()]);
    sides.b.pack_ids = sides.a.pack_ids.clone();
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0 });
    cm.match_fixture();
    assert!(cm.rows[0].found());
    assert!(!cm.rows[1].found());
    assert!(Filter::Ambiguous.keeps(&cm.rows[1]));
    cm.pick(1, BPlace { map: Some(1), address: 0x1040 });
    assert!(cm.rows[1].found());
    cm.clear_pick(1);
    assert!(!cm.rows[1].found());
}

fn recipients_with_shared_id() -> CompareMaps {
    let (mut sides, mut maps) = synthetic(1, false);
    let mut road = maps.remove(0);
    road.factor = 2.;
    let mut track = road.clone();
    track.factor = 3.;
    sides.a.pack_ids = Arc::new(vec!["one".into()]);
    sides.b.maps = Arc::new(vec![road, track]);
    sides.b.pack_ids = Arc::new(vec!["one".into(), "two".into()]);
    sides.b.pack_names = Arc::new(HashMap::from([("one".into(), "Road".into()), ("two".into(), "Track".into())]));
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0 });
    cm.wait();
    cm
}

#[test]
fn automatic_rematch_resets_only_the_changed_recipient_scale() {
    let mut cm = recipients_with_shared_id();
    cm.pick(0, BPlace { map: Some(1), address: 0x1000 });
    cm.open_window(0);
    cm.windows[0].scales = ["Raw".into(), "Raw".into()];
    cm.set_bytes(Which::B, Arc::new(vec![1; cm.sides.b.bytes.len()]));
    cm.wait();
    assert_eq!(cm.windows[0].scales, ["Raw", "Raw"], "a byte refresh kept the manual pairing");
    assert_eq!(cm.b_map(&cm.rows[0]).unwrap().factor, 3.);
    cm.match_fixture();
    assert_eq!(cm.rows[0].row.b.unwrap().map, Some(0));
    assert_eq!(cm.windows[0].scales, ["Raw", ""]);
    let displayed = cm.b_map(&cm.rows[0]).unwrap().in_scale(&cm.windows[0].scales[1]).unwrap();
    assert_eq!(displayed.value_of(4), 8.);
}

#[test]
fn duplicate_picker_labels_identify_the_pack_and_unit_after_selection() {
    let mut h = harness(recipients_with_shared_id());
    h.run();
    h.get_by_label("Choose map in B for row 0").click();
    h.run();
    h.get_by_label("1000 (Map 0) · Road · Nm");
    h.get_by_label("1000 (Map 0) · Track · Nm").click();
    h.run();
    let cm = &mut h.state_mut().cm;
    assert_eq!(cm.rows[0].row.b.unwrap().map, Some(1));
    cm.open_window(0);
    cm.open = false;
    h.run();
    h.get_by_label("at 1000 in B, selected manually · Track · Nm");
}

#[test]
fn manual_pair_can_be_changed_and_cleared_without_losing_other_choices() {
    let (mut sides, defs) = synthetic(2, false);
    sides.b.maps = Arc::new(defs);
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0 });
    cm.wait();
    cm.filter = Filter::All;
    let first = BPlace { map: Some(0), address: 0x1000 };
    let second = BPlace { map: Some(1), address: 0x1040 };
    cm.pick(1, first);
    cm.pick(0, first);
    let before = cm.pairing_revision;
    cm.pick(0, BPlace { map: Some(1), address: 0x1000 });
    assert_eq!(cm.pairing_revision, before, "a stale address cannot replace an accepted pick");
    assert_eq!(cm.choices[&cm.rows[0].key], first);
    let mut h = harness(cm);
    h.run();
    h.get_by_label("Change map in B for row 0").click();
    h.run();
    h.get_by_label("1040 (Map 1)").click();
    h.run();
    assert_eq!(h.state().cm.rows[0].row.b, Some(second));
    assert_eq!(h.state().cm.pairing_revision, before + 1);
    assert!(h.state().cm.only_b.is_empty());
    h.get_by_label("Change map in B for row 0").click();
    h.run();
    h.get_by_label("Clear pairing").click();
    h.run();
    let cm = &mut h.state_mut().cm;
    assert_eq!(cm.pairing_revision, before + 2);
    cm.set_bytes(Which::B, Arc::new(vec![1; cm.sides.b.bytes.len()]));
    cm.wait();
    assert!(Filter::NotFoundInB.keeps(&cm.rows[0]));
    assert!(!cm.rows[0].picked);
    assert_eq!(cm.rows[0].row.b, None);
    assert_eq!(cm.rows[1].row.b, Some(first));
    assert_eq!(cm.only_b, vec![1]);
}

#[test]
fn a_matching_recipient_uses_its_own_scaling_and_write_permissions() {
    let (mut sides, _) = synthetic(1, false);
    let mut recipient = compare::moved(&sides.a.maps[0], 0x100).unwrap();
    recipient.map_id = "recipient".into();
    recipient.factor = 2.0;
    recipient.read_only = true;
    sides.b.maps = Arc::new(vec![recipient.clone()]);
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0x100 });
    cm.match_fixture();
    cm.set_ticked(0, true);
    assert_eq!(cm.ticked()[0].b_map.as_ref(), Some(&recipient));
    cm.open_window(0);
    let mut h = harness(cm);
    h.run();
    h.run();
    h.get_by_label("Use A's values").click();
    h.run();
    assert!(h.state().b_history.is_empty());
}

#[test]
fn a_read_only_side_refuses_the_copy() {
    let (sides, maps) = synthetic(4, true);
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0x100 });
    cm.match_fixture();
    cm.open_window(0);
    let mut h = harness(cm);
    h.run();
    h.run();
    assert!(h.state().cm.rows[0].comparable());
    h.get_by_label("Use A's values").click();
    h.run();
    let s = h.state();
    assert!(s.b_history.is_empty(), "nothing written to a read-only side");
    let at = maps[0].address as usize + 0x100;
    assert_eq!(s.b_image.data()[at], s.cm.sides.b.bytes[at]);
    // B's values into A is allowed: A is writable.
    h.get_by_label("Use B's values").click();
    h.run();
    assert_eq!(h.state().a_writes, 1);
}

#[test]
fn hovering_a_cell_shows_both_sides_and_references() {
    let (sides, _) = synthetic(2, false);
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0x100 });
    cm.match_fixture();
    cm.open_window(0);
    cm.open = false; // only the map window
    let mut h = harness(cm);
    h.run();
    h.run();
    // Over the first cell: past the row breakpoints, below the column ones.
    let rect = h.get_by_label("Side A table").rect();
    h.event(egui::Event::PointerMoved(rect.min + egui::vec2(52.0, 27.0)));
    h.run();
    let hover = h.state().cm.windows[0].hover.clone().expect("hover text");
    assert!(hover.contains("A-ref") && hover.contains("B-ref") && hover.contains("B − A"), "{hover}");
    // The 2D and 3D views draw too, side by side or one above the other.
    h.get_by_label("2D").click();
    h.run();
    h.get_by_label("3D").click();
    h.run();
    h.get_by_label("One above the other").click();
    h.run();
    assert!(h.state().cm.windows[0].stacked);
    assert_eq!(h.state().cm.windows[0].view, PairView::Surface);
}

#[test]
fn a_paired_row_matches_either_definition_once_and_tracks_revised_pairings() {
    let (mut sides, mut maps) = synthetic(1, false);
    maps[0].address = 0x2345;
    maps[0].name = "Recipient limit".into();
    maps[0].symbol = "TORQUE_LIMIT".into();
    maps[0].folder = "Engine/Load".into();
    sides.b.maps = Arc::new(maps);
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0 });
    cm.wait();
    cm.filter = Filter::All;
    cm.pick(0, BPlace { map: Some(0), address: 0x2345 });
    for query in ["Map 0", "0x1000", "recipient", "torque_limit", "ENGINE", "0x2345"] {
        cm.search = query.into();
        assert_eq!(cm.shown(), &[ReportIndex::Donor(0)], "{query}");
    }
    cm.clear_pick(0);
    assert_eq!(cm.shown(), &[ReportIndex::OnlyB(0)]);
    cm.match_fixture();
    assert_eq!(cm.shown(), &[ReportIndex::Donor(0)]);
    cm.filter = Filter::OnlyInB;
    assert!(cm.shown().is_empty());
}

#[test]
fn inferred_recipient_is_searchable_at_its_own_address() {
    let (sides, _) = synthetic(1, false);
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0x100 });
    cm.match_fixture();
    cm.search = "0x1100".into();
    assert_eq!(cm.shown(), &[ReportIndex::Donor(0)]);
}

#[test]
fn report_separates_recipient_only_maps_from_donors_and_searches_both() {
    let matched = MapDef::new("Shared", "e", 0, 2, 1, DataMode::U8);
    let only_a = MapDef::new("Donor", "e", 2, 1, 1, DataMode::U8);
    let extra = MapDef::new("Recipient", "e", 3, 1, 1, DataMode::U8);
    let sides = Sides {
        a: SideInput::new("A", vec![matched.clone(), only_a], vec![10, 20, 30]),
        b: SideInput::new("B", vec![extra, matched], vec![10, 20, 40, 50]),
    };
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0 });
    cm.match_fixture();
    assert_eq!(cm.shown().len(), 3);
    cm.filter = Filter::OnlyInB;
    assert_eq!(cm.shown(), &[ReportIndex::OnlyB(0)]);
    assert!(cm.shown_donors().is_empty());
    cm.filter = Filter::NotFoundInB;
    assert_eq!(cm.shown(), &[ReportIndex::Donor(1)]);
    cm.filter = Filter::All;
    cm.search = "recipient".into();
    assert_eq!(cm.shown(), &[ReportIndex::OnlyB(0)]);
    let mut h = harness(cm);
    h.run();
    h.get_by_label("Recipient");
    h.get_by_label("Tick all shown").click();
    h.run();
    assert!(h.state().cm.ticked().is_empty());
    assert!(h.state().cm.ticks.is_empty());
}

#[test]
fn matching_uploads_once_only_on_explicit_action() {
    let map = MapDef::new("Pressure", "e", 0, 2, 1, DataMode::U8);
    let sides = Sides {
        a: SideInput::new("A", vec![map.clone()], vec![20, 30]).with_reference("Original", vec![10, 30]),
        b: SideInput::new("B", vec![map], vec![10, 30]),
    };
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0 });
    cm.wait();
    let mut h = harness(cm);
    h.run();
    assert!(h.query_by_label("Match maps").is_none());
    let (fake, service) = le_services::testing::FakeServices::new().shared();
    h.state_mut().cm.set_provider(Some(service));
    h.run();
    assert!(h.query_by_label_contains("Send and retain").is_none());
    h.get_by_label("Find regional offsets").click();
    h.step();
    h.state_mut().cm.wait();
    h.run();
    assert_eq!(fake.count("match maps"), 0);
    h.get_by_label("Match maps").click();
    h.step();
    h.state_mut().cm.wait();
    h.run();
    assert!(h.state().cm.approved.is_some());
    assert_eq!(fake.count("match maps"), 1);
    h.state_mut().cm.set_alignment(Alignment { offset: 1 });
    h.state_mut().cm.wait();
    h.run();
    assert!(h.state().cm.approved.is_none());
    assert_eq!(fake.count("match maps"), 1);
}

#[test]
fn empty_a_still_lists_b_without_permitting_import() {
    let sides = Sides {
        a: SideInput::new("A", vec![], vec![0]),
        b: SideInput::new("B", vec![MapDef::new("B map", "e", 0, 1, 1, DataMode::U8)], vec![7]),
    };
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0 });
    cm.match_fixture();
    assert_eq!(cm.shown(), &[ReportIndex::OnlyB(0)]);
    cm.set_ticked(0, true);
    assert!(cm.ticked().is_empty());
    let mut h = harness(cm);
    h.run();
    h.get_by_label("B map");
}

#[test]
fn list_and_detail_agree_on_values_bytes_and_measurement_units() {
    let a = MapDef::new("Pressure", "e", 0, 2, 1, DataMode::U8);
    let mut b = a.clone();
    b.factor = 2.;
    let sides = Sides { a: SideInput::new("A", vec![a], vec![20, 30]), b: SideInput::new("B", vec![b], vec![20, 30]) };
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0 });
    cm.match_fixture();
    cm.filter = Filter::DifferentBetweenSides;
    assert_eq!(cm.shown_donors(), vec![0]);
    cm.filter = Filter::DifferentBytes;
    assert!(cm.shown().is_empty());
    cm.open_window(0);
    cm.open = false;
    let mut h = harness(cm);
    h.run();
    h.get_by_label("Bytes same");
    h.get_by_label("Values or axes differ");
    h.get_by_label_contains("Max Δ 30");
    let cm = &mut h.state_mut().cm;
    cm.set_bytes(Which::B, Arc::new(vec![10, 15]));
    cm.match_fixture();
    assert_eq!(cm.shown_donors(), vec![0]);
    cm.filter = Filter::DifferentBetweenSides;
    assert!(cm.shown().is_empty());
    h.run();
    h.get_by_label("Bytes differ");
    h.get_by_label("Values and axes match");
    h.get_by_label_contains("Max Δ 0");
}

#[test]
fn direct_copy_honours_word_boundaries_and_rejects_unreviewed_units_and_stale_targets() {
    let mut a = MapDef::new("Map", "e", 0, 2, 1, DataMode::U16HiLo);
    a.cell_stride = 1;
    a.unit = "bar".into();
    let mut b = a.clone();
    b.factor = 2.;
    let src = Image::new(vec![0, 10, 0, 0, 20]);
    let mut target = Image::new(vec![0, 0, 0xFA, 0, 0]);
    let copy = |b: &MapDef, image: &Image| Write::prepare(Which::B, &a, b, true, &src, image, std::slice::from_ref(b));
    let write = copy(&b, &target).unwrap();
    let word = 0..1;
    let gap = 2..3;
    assert!(write.touches(std::slice::from_ref(&word), &[]));
    assert!(write.touches(&[], std::slice::from_ref(&word)));
    assert!(!write.touches(std::slice::from_ref(&gap), std::slice::from_ref(&gap)));
    let mut history = History::default();
    let proposal = write.proposal(&target).unwrap();
    history.apply(&mut target, proposal);
    assert_eq!(target.data(), &[0, 5, 0xFA, 0, 10]);
    assert!(write.proposal(&target).is_err());
    history.undo(&mut target).unwrap();
    assert_eq!(target.data(), &[0, 0, 0xFA, 0, 0]);
    b.unit = "kPa".into();
    assert!(copy(&b, &target).is_err());
    b.unit = "rpm".into();
    assert!(copy(&b, &target).is_err());
}

#[test]
fn an_ambiguous_choice_is_kept_for_the_session() {
    let a_bytes = noise(0x8000, 5);
    let am = MapDef::new("Twin", "e", 0x1000, 4, 4, DataMode::U8);
    let b_bytes = noise(0x9000, 6);
    // Two maps of B named "Twin" with the same structure, neither where the offset puts it.
    let b1 = MapDef::new("Twin", "e", 0x1100 + 0x20, 4, 4, DataMode::U8);
    let b2 = MapDef::new("Twin", "e", 0x1100 + 0x40, 4, 4, DataMode::U8);
    let sides = Sides {
        a: SideInput::new("A", vec![am], a_bytes.clone()).with_reference("Original", a_bytes),
        b: SideInput::new("B", vec![b1, b2], b_bytes.clone()).with_reference("Original", b_bytes),
    };
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0x100 });
    cm.filter = Filter::All;
    cm.match_fixture();
    assert_eq!(cm.rows[0].row.how, How::Ambiguous);
    assert!(!cm.rows[0].found());
    assert!(cm.only_b.is_empty());
    assert!(Filter::Ambiguous.keeps(&cm.rows[0]));
    assert!(!Filter::NotFoundInB.keeps(&cm.rows[0]));
    let mut h = harness(cm);
    h.run();
    h.get_by_label("Place in B for row 0").click();
    h.run();
    h.get_by_label("1140 (Twin)").click();
    h.run();
    {
        let s = h.state_mut();
        let r = &s.cm.rows[0];
        assert!(r.picked && r.found());
        assert!(!Filter::Ambiguous.keeps(r));
        assert_eq!(s.cm.only_b, vec![0]);
        assert_eq!(r.row.b.unwrap().address, 0x1140);
        assert!(r.row.b_equals_a.is_some(), "values compared at the place picked");
        // Working bytes changed, but both Original inputs and the
        // approved candidate list are unchanged.
        let mut b = s.cm.sides.b.bytes.to_vec();
        b[0] ^= 0xFF;
        s.cm.set_bytes(Which::B, Arc::new(b));
        s.cm.wait();
        let r = &s.cm.rows[0];
        assert!(r.picked);
        assert_eq!(r.row.b.unwrap().address, 0x1140);
        assert_eq!(s.cm.only_b, vec![0]);
        // A different matching image invalidates the choice without uploading again.
        s.cm.sides.b.reference = None;
        let mut changed = s.cm.sides.b.bytes.to_vec();
        changed[0] ^= 0xFF;
        s.cm.set_bytes(Which::B, Arc::new(changed));
        s.cm.wait();
        assert!(!s.cm.rows[0].picked && s.cm.rows[0].row.b.is_none());
        assert!(s.cm.approved.is_none());
        assert!(Filter::NotFoundInB.keeps(&s.cm.rows[0]));
        assert_eq!(s.cm.only_b, vec![0, 1]);
    }
}

#[test]
fn ticked_maps_go_to_import_changes() {
    let (sides, maps) = synthetic(3, false);
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0x100 });
    cm.filter = Filter::All;
    cm.match_fixture();
    let mut h = harness(cm);
    h.run();
    h.get_by_label(&format!("Tick {}", maps[0].name)).click();
    h.run();
    h.get_by_label_contains("Send to Import changes").click();
    h.run();
    let s = h.state();
    assert_eq!(s.imports.len(), 1);
    assert_eq!(s.imports[0].len(), 1);
    assert_eq!(s.imports[0][0].a, 0);
    assert_eq!(s.imports[0][0].b_map.as_ref().unwrap().address, maps[0].address + 0x100);
    assert!(s.cm.note.as_deref().unwrap().contains("sent to Import changes"));
}

#[test]
fn an_offset_too_large_to_negate_is_refused() {
    for text in ["--8000000000000000", "-8000000000000000", "7FFFFFFFFFFFFFFF0", "-", "+", ""] {
        assert_eq!(parse_offset(text), None, "{text:?}");
    }
}

#[test]
fn the_offset_and_sorting() {
    assert_eq!(parse_offset("800"), Some(0x800));
    assert_eq!(parse_offset("-0x1A0"), Some(-0x1A0));
    assert_eq!(parse_offset("40h"), Some(0x40));
    assert_eq!(parse_offset("zz"), None);
    assert_eq!(offset_text(-0x1A0), "-1A0");
    let (sides, _) = synthetic(20, false);
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0 });
    cm.match_fixture();
    cm.filter = Filter::All;
    // Far from the true offset (beyond the matching slack) nothing is found by bytes.
    cm.set_alignment(Alignment { offset: 0x4000 });
    cm.match_fixture();
    assert!(cm.shown_donors().iter().all(|&i| !cm.rows[i].found()));
    cm.set_alignment(Alignment { offset: 0x100 });
    cm.match_fixture();
    assert!(cm.rows.iter().all(|r| r.found()));
    cm.sort = Column::Map;
    cm.descending = true;
    let first = cm.shown_donors()[0];
    assert_eq!(cm.sides.a.maps[cm.rows[first].row.a].name, "Map 9");
}

/// 5,000 maps on each side of an 8 MiB file: the work runs in the
/// background and no frame waits for it.
#[test]
fn five_thousand_maps_per_side_do_not_block_a_frame() {
    let len = 8 << 20;
    let a_bytes = le_core::synthetic_image(len, 11);
    let a_maps: Vec<MapDef> = (0..5000u64)
        .map(|i| {
            let mut m = MapDef::new(&format!("Map {i}"), "e", 0x1000 + i * 0x600, 16, 12, DataMode::U16HiLo);
            m.symbol = format!("SYM_{i}");
            m
        })
        .collect();
    let mut a_cur = a_bytes.clone();
    for m in a_maps.iter().step_by(50) {
        a_cur[m.address as usize + 1] ^= 1;
    }
    let shift = 0x40i64;
    let mut b = vec![0u8; shift as usize];
    b.extend_from_slice(&a_bytes[..len - shift as usize]);
    let b_maps: Vec<MapDef> = a_maps
        .iter()
        .map(|m| {
            let mut x = compare::moved(m, shift).unwrap();
            x.map_id = le_core::maps::new_id();
            x
        })
        .collect();
    let sides = Sides {
        a: SideInput::new("A", a_maps, a_cur).with_reference("Original", a_bytes),
        b: SideInput::new("B", b_maps, b.clone()).with_reference("Original", b),
    };

    let mut cm = CompareMaps::open(sides, Alignment { offset: shift });
    // The work waits until the test lets it go. A frame that waited for it, or
    // did it itself, would be seen however fast the PC is.
    let (go, hold) = std::sync::mpsc::channel();
    cm.hold = Some(hold);
    cm.restart();
    let mut h = harness(cm);
    for _ in 0..3 {
        h.step();
        assert!(h.state().cm.is_computing(), "a frame came back before the work was done");
    }
    assert_eq!(COMPUTED_HERE.get(), 0, "no frame works the rows out itself");
    go.send(()).unwrap();
    let started = Instant::now();
    while h.state().cm.is_computing() {
        assert!(started.elapsed() < crate::tests::PATIENCE, "the work never finished");
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    assert_eq!(h.state().cm.rows.len(), 5000);
    assert_eq!(COMPUTED_HERE.get(), 0, "no frame works the rows out itself");
    h.state_mut().cm.match_fixture();
    // The list of 5,000 rows, all shown, builds only those in view.
    h.state_mut().cm.filter = Filter::All;
    h.step();
    h.step();
    let built = h.query_all_by_label_contains("SYM_").count();
    assert!((1..200).contains(&built), "{built} rows built");
    assert_eq!(COMPUTED_HERE.get(), 0, "drawing the list works no rows out");
    let s = h.state();
    assert_eq!(s.cm.rows.len(), 5000);
    assert!(s.cm.rows.iter().all(|r| r.row.how == How::BySymbol), "every map found by symbol");
    assert_eq!(s.cm.rows.iter().filter(|r| r.row.is_changed_in_a()).count(), 100);
}

#[test]
fn an_equal_copy_of_a_sides_bytes_is_kept_without_reworking_the_rows() {
    let (sides, _) = synthetic(2, false);
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0x100 });
    cm.wait();
    let before = (cm.generation, cm.inputs_version, cm.rows_version, cm.pairing_revision);
    for which in [Which::A, Which::B] {
        let copy = Arc::new(cm.sides.get(which).bytes.to_vec());
        cm.set_bytes(which, copy.clone());
        // Kept, so that the next frame settles it by pointer rather than byte by byte.
        assert!(Arc::ptr_eq(&cm.sides.get(which).bytes, &copy), "side {}", which.name());
    }
    assert_eq!((cm.generation, cm.inputs_version, cm.rows_version, cm.pairing_revision), before);
    assert!(!cm.is_computing());
}

#[test]
fn the_list_draws_the_cached_rows_without_copying_them() {
    let (sides, _) = synthetic(3, false);
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0x100 });
    cm.filter = Filter::All;
    cm.match_fixture();
    let mut h = harness(cm);
    h.run();
    let first = h.state().cm.drawn;
    assert_eq!(first, h.state().cm.shown.as_ptr() as usize, "the table draws the cache itself");
    h.step();
    assert_eq!(h.state().cm.drawn, first, "and the same one on the next frame");
}

#[test]
fn the_shown_rows_follow_the_search_the_sort_and_its_direction() {
    let (sides, _) = synthetic(3, false);
    let mut cm = CompareMaps::open(sides, Alignment { offset: 0x100 });
    cm.filter = Filter::All;
    cm.match_fixture();
    let [first, second, third] = [0, 1, 2].map(ReportIndex::Donor);
    assert_eq!(cm.shown(), &[first, second, third]);
    cm.descending = true;
    assert_eq!(cm.shown(), &[third, second, first]);
    // Only the first map differs from its reference, so it sorts apart from the rest.
    cm.sort = Column::ChangedInA;
    assert_eq!(cm.shown()[0], first);
    cm.search = "Map 2".into();
    assert_eq!(cm.shown(), &[third]);
    cm.search.clear();
    assert_eq!(cm.shown().len(), 3);
}

/// The map window alone: A's one map, and B with two candidates for it at
/// factors 2 and 3, the first picked.
fn picked_pair_window() -> Harness<'static, State> {
    let mut cm = recipients_with_shared_id();
    cm.pick(0, BPlace { map: Some(0), address: 0x1000 });
    cm.open_window(0);
    cm.open = false;
    let mut h = harness(cm);
    h.run();
    h.run();
    let rect = h.get_by_label("Side A table").rect();
    h.event(egui::Event::PointerMoved(rect.min + egui::vec2(52.0, 27.0)));
    h.run();
    h
}

/// What the next frame says about the cell under the pointer.
fn next_hover(h: &mut Harness<'static, State>) -> String {
    h.state_mut().cm.windows[0].hover = None;
    h.step();
    h.state().cm.windows[0].hover.clone().expect("hover text")
}

/// The first cell of each side as the hover text must give it.
fn assert_first_cell(hover: &str, a: u8, b: u32) {
    assert!(hover.starts_with(&format!("A {a} Nm ")), "{hover}");
    assert!(hover.contains(&format!("\nB {b} Nm ")), "{hover}");
}

fn every_shape(h: &Harness<'static, State>) -> Vec<egui::Shape> {
    fn flatten(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| flatten(s, out)),
            s => out.push(s.clone()),
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|c| flatten(&c.shape, &mut out));
    out
}

/// The points of the lines drawn in `colour`.
fn lines_in(h: &Harness<'static, State>, colour: Color32) -> Vec<Vec<Pos2>> {
    every_shape(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::LineSegment { points, stroke } if stroke.color == colour => Some(points.to_vec()),
            egui::Shape::Path(path) if path.stroke.color == egui::epaint::ColorMode::Solid(colour) => Some(path.points),
            _ => None,
        })
        .collect()
}

#[test]
fn the_map_window_follows_an_edit_on_either_side_on_the_next_frame() {
    let mut h = picked_pair_window();
    let cm = &h.state().cm;
    let (a, b) = (cm.sides.a.bytes[0x1000], cm.sides.b.bytes[0x1000]);
    assert_first_cell(&next_hover(&mut h), a, u32::from(b) * 2);
    for (which, value) in [(Which::B, 7u8), (Which::A, 9u8)] {
        let cm = &mut h.state_mut().cm;
        let mut bytes = cm.sides.get(which).bytes.to_vec();
        bytes[0x1000] = value;
        cm.set_bytes(which, Arc::new(bytes));
        cm.wait();
        let (a, b) = (cm.sides.a.bytes[0x1000], cm.sides.b.bytes[0x1000]);
        assert_first_cell(&next_hover(&mut h), a, u32::from(b) * 2);
    }
    assert_eq!(h.state().cm.sides.a.bytes[0x1000], 9);
    assert_eq!(h.state().cm.sides.b.bytes[0x1000], 7);
}

#[test]
fn the_map_window_follows_the_pairing_the_scale_and_new_definitions_on_the_next_frame() {
    let mut h = picked_pair_window();
    let cm = &h.state().cm;
    let (a, b) = (cm.sides.a.bytes[0x1000], u32::from(cm.sides.b.bytes[0x1000]));
    assert_first_cell(&next_hover(&mut h), a, b * 2);

    h.state_mut().cm.pick(0, BPlace { map: Some(1), address: 0x1000 });
    assert_first_cell(&next_hover(&mut h), a, b * 3);
    h.get_by_label("at 1000 in B, selected manually · Track · Nm");

    h.state_mut().cm.windows[0].scales[1] = "Raw".into();
    // Raw numbers have no unit to hold against A's, so only A is described.
    let hover = next_hover(&mut h);
    assert!(hover.starts_with(&format!("A {a} Nm ")) && !hover.contains("\nB "), "{hover}");
    h.state_mut().cm.windows[0].scales[1].clear();
    assert_first_cell(&next_hover(&mut h), a, b * 3);

    h.state_mut().cm.clear_pick(0);
    h.step();
    h.get_by_label("A only");
    h.get_by_label("Not found in B.");
    h.state_mut().cm.pick(0, BPlace { map: Some(0), address: 0x1000 });
    h.step();
    h.get_by_label("at 1000 in B, selected manually · Road · Nm");

    let cm = &mut h.state_mut().cm;
    let mut sides = cm.sides.clone();
    sides.a.title = "Renamed".into();
    let mut b_maps = sides.b.maps.to_vec();
    b_maps[0].factor = 5.;
    sides.b.maps = Arc::new(b_maps);
    cm.sides.a.pack_ids = Arc::new(vec!["one".into()]);
    cm.set_sides(sides);
    cm.wait();
    cm.pick(0, BPlace { map: Some(0), address: 0x1000 });
    h.step();
    h.get_by_label_contains("A: Renamed (against Original)");
}

#[test]
fn the_map_window_follows_the_colours_and_the_view_on_the_next_frame() {
    let mut h = picked_pair_window();
    let cell_fills = |h: &Harness<'static, State>, green: bool| {
        every_shape(h)
            .iter()
            .filter(|s| match s {
                egui::Shape::Rect(r) => {
                    let [red, g, blue, _] = r.fill.to_array();
                    r.rect.height() == 17.0 && red == 0 && (if green { g > 0 && blue == 0 } else { blue > 0 && g == 0 })
                }
                _ => false,
            })
            .count()
    };
    assert_eq!(cell_fills(&h, true) + cell_fills(&h, false), 0);
    let cm = &mut h.state_mut().cm;
    (cm.higher, cm.lower) = (Color32::from_rgb(0, 255, 0), Color32::from_rgb(0, 255, 0));
    h.step();
    assert!(cell_fills(&h, true) > 0);
    let cm = &mut h.state_mut().cm;
    (cm.higher, cm.lower) = (Color32::from_rgb(0, 0, 255), Color32::from_rgb(0, 0, 255));
    h.step();
    assert_eq!(cell_fills(&h, true), 0);
    assert!(cell_fills(&h, false) > 0);

    // B's lines over A's curve, built from B's values.
    let b_over_a = Color32::from_rgb(230, 190, 40);
    h.state_mut().cm.windows[0].view = PairView::Curve;
    h.step();
    h.run();
    let before = lines_in(&h, b_over_a);
    assert!(!before.is_empty());
    let cm = &mut h.state_mut().cm;
    let mut bytes = cm.sides.b.bytes.to_vec();
    bytes[0x1000..0x1010].iter_mut().for_each(|v| *v = !*v);
    cm.set_bytes(Which::B, Arc::new(bytes));
    cm.wait();
    h.step();
    let after = lines_in(&h, b_over_a);
    assert!(!after.is_empty() && after != before);
}

#[test]
fn the_map_window_works_its_figures_out_once_until_something_changes() {
    let mut h = picked_pair_window();
    let worked = |h: &Harness<'static, State>| h.state().cm.windows[0].worked.clone().expect("worked out");
    let first = worked(&h);
    h.run();
    assert!(Arc::ptr_eq(&first, &worked(&h)), "kept while nothing changes, the pointer resting on a cell");
    h.state_mut().cm.windows[0].view = PairView::Curve;
    h.run();
    assert!(Arc::ptr_eq(&first, &worked(&h)), "and through a change of view");
    h.state_mut().cm.pick(0, BPlace { map: Some(1), address: 0x1000 });
    h.step();
    assert!(!Arc::ptr_eq(&first, &worked(&h)));
}
