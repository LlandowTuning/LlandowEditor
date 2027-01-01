use super::*;
use eframe::egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn harness(len: usize) -> Harness<'static, HexGrid> {
    let bytes: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
    let mut h = crate::test_harness().with_size([1000.0, 600.0]).build_ui_state(
        |ui, grid: &mut HexGrid| {
            grid.handle_keys(ui);
            grid.show(ui);
            grid.paste_window(ui.ctx());
        },
        HexGrid::new(Image::new(bytes)),
    );
    h.run();
    h
}

fn key(h: &mut Harness<'static, HexGrid>, key: Key, modifiers: Modifiers) {
    h.key_press_modifiers(modifiers, key);
    h.run();
}

fn label(text: &str, start: usize, end: usize) -> MapLabel {
    MapLabel {
        layout: None,
        axes: Vec::new(),
        range: start..end,
        text: text.into(),
        pack_id: "p".into(),
        map_id: text.into(),
        step: 1,
        potential: false,
    }
}

#[test]
fn next_and_previous_map_with_alt_arrows() {
    let mut h = harness(0x4000);
    h.state_mut().map_labels = vec![label("A", 0x100, 0x140), label("B", 0x800, 0x900), label("C", 0x2000, 0x2010)];
    key(&mut h, Key::ArrowDown, Modifiers::ALT);
    assert_eq!(h.state().cursor, 0x100);
    key(&mut h, Key::ArrowDown, Modifiers::ALT);
    assert_eq!(h.state().cursor, 0x800);
    assert!(h.state().note.as_deref().unwrap().contains("map 2 of 3: B"));
    key(&mut h, Key::ArrowDown, Modifiers::ALT);
    key(&mut h, Key::ArrowDown, Modifiers::ALT);
    assert_eq!(h.state().cursor, 0x2000);
    assert!(h.state().note.as_deref().unwrap().contains("no later map"));
    key(&mut h, Key::ArrowUp, Modifiers::ALT);
    assert_eq!(h.state().cursor, 0x800);
    // Each map jump is in the history.
    key(&mut h, Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.state().cursor, 0x2000);
}

#[test]
fn notes_draw_step_and_tick_the_overview() {
    let mut h = harness(0x4000);
    h.state_mut().marks.set_notes(vec![
        NoteMark { range: 0x300..0x304, id: "b".into(), title: "second".into(), marker: true },
        NoteMark { range: 0x40..0x41, id: "a".into(), title: "first".into(), marker: false },
    ]);
    h.run();
    assert_eq!(h.state().note_at(0x302).map(|n| n.id.as_str()), Some("b"));
    assert!(h.state().note_at(0x304).is_none());
    key(&mut h, Key::ArrowDown, Modifiers::ALT | Modifiers::SHIFT);
    assert_eq!(h.state().cursor, 0x40);
    key(&mut h, Key::ArrowDown, Modifiers::ALT | Modifiers::SHIFT);
    assert_eq!(h.state().cursor, 0x300);
    assert!(h.state().note.as_deref().unwrap().contains("note 2 of 2: second"));
    key(&mut h, Key::ArrowUp, Modifiers::ALT | Modifiers::SHIFT);
    assert_eq!(h.state().cursor, 0x40);
    let ticks = h.state().marks.ticks.as_ref().expect("drawn").2.clone();
    assert!(ticks.iter().filter(|&&t| t).count() >= 2);
    // Ctrl+Shift+N asks for a note over the selection or the cursor cell.
    key(&mut h, Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(h.state().marks.ask, Some(MarkAsk::Note(0x40..0x41)));
}

#[test]
fn f12_follows_a_pointer_and_alt_left_comes_back() {
    let mut h = harness(0x4000);
    {
        let g = h.state_mut();
        g.image.write(0x20, &[0x00, 0x00, 0x12, 0x34]);
        g.set_mode(DataMode::U32HiLo);
        g.move_cursor(0x20, false);
    }
    key(&mut h, Key::F12, Modifiers::NONE);
    assert_eq!(h.state().cursor, 0x1234, "{:?}", h.state().note);
    key(&mut h, Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(h.state().cursor, 0x20);
    // With regions, the pointer is a logical address.
    {
        let g = h.state_mut();
        g.marks.addresses = AddressMap::new(
            vec![le_core::address::Span { kind: le_core::project::RegionKind::Flash, start: 0x8000_0000, length: 0x4000, offset: Some(0) }],
            0x4000,
        );
        g.image.write(0x20, &[0x80, 0x00, 0x01, 0x00]);
    }
    key(&mut h, Key::F12, Modifiers::NONE);
    assert_eq!(h.state().cursor, 0x100);
    h.state_mut().move_cursor(0x24, false);
    key(&mut h, Key::F12, Modifiers::NONE);
    assert_eq!(h.state().cursor, 0x24, "{:?}", h.state().note);
    assert!(h.state().note.as_deref().unwrap().contains("leads nowhere"));
    // The address column switches with Ctrl+Shift+A.
    assert_eq!(h.state().address_label(0x10), "00000010");
    key(&mut h, Key::A, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(h.state().address_label(0x10), "80000010");
}

#[test]
fn copy_and_paste_round_trip_as_one_undo_step() {
    for (fmt, mods) in [
        (ClipFormat::Tsv, None),
        (ClipFormat::CArray, Some(Modifiers::COMMAND | Modifiers::ALT)),
        (ClipFormat::Hex, Some(Modifiers::COMMAND | Modifiers::SHIFT)),
    ] {
        let mut h = harness(0x1000);
        {
            let g = h.state_mut();
            g.set_mode(DataMode::U16HiLo);
            g.move_cursor(0x20, false);
            g.move_cursor(0x46, true);
        }
        h.run();
        match mods {
            None => h.event(Event::Copy),
            Some(m) => h.key_press_modifiers(m, Key::C),
        }
        h.run();
        let text = h.state().marks.copied.clone().expect("copied");
        assert_eq!(clip::detect(&text), fmt, "{text}");
        let before: Vec<u8> = h.state().image.data()[0x20..0x48].to_vec();
        // Paste it 0x100 further on: a preview first, nothing written yet.
        {
            let g = h.state_mut();
            g.clear_selection();
            g.move_cursor(0x120, false);
        }
        h.event(Event::Paste(text));
        h.run();
        h.run();
        assert!(h.state().marks.paste.is_some());
        assert_ne!(h.state().image.data()[0x120..0x148], before[..]);
        h.get_by_label("Apply").click();
        h.run();
        assert!(h.state().marks.paste.is_none());
        assert_eq!(h.state().image.data()[0x120..0x148], before[..], "{fmt:?}");
        h.state_mut().undo();
        assert_eq!(h.state().image.data()[0x120..0x148], h.state().image.baseline()[0x120..0x148], "one undo takes the whole paste back");
        h.state_mut().redo();
        assert_eq!(h.state().image.data()[0x120..0x148], before[..], "and one redo puts it back");
    }
}

#[test]
fn a_paste_that_does_not_fit_says_why_and_writes_nothing() {
    let mut h = harness(0x100);
    h.state_mut().move_cursor(0xFE, false);
    h.event(Event::Paste("01 02 03 04".into()));
    h.run();
    h.run();
    assert!(matches!(&h.state().marks.paste, Some(PastePlan { result: Err(e), .. }) if e.contains("past the end")));
    assert!(h.query_by_label("Apply").is_none());
    key(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().marks.paste.is_none());
    assert_eq!(h.state().image.changed_bytes(), 0);
}
