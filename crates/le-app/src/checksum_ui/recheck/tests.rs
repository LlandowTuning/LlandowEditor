use super::*;
use le_core::Image;
use le_services::ServiceRegistry;

/// A file of zeros with one block, "Sum": an 8-bit sum over 10h..18h stored at 18h, which holds.
struct Fixture {
    grid: HexGrid,
    win: ChecksumWindow,
    registry: ServiceRegistry,
    names: std::collections::BTreeMap<String, String>,
    ctx: egui::Context,
}

impl Fixture {
    fn new() -> Fixture {
        let mut win = ChecksumWindow::default();
        win.file.blocks.push(Block::new(
            "Sum",
            presets()[0].1.clone(),
            vec![0x10..0x18],
            Storage { offset: 0x18, order: Order::Big, with_complement: false },
        ));
        Fixture {
            grid: HexGrid::new(Image::new(vec![0; 0x40])),
            win,
            registry: ServiceRegistry::default(),
            names: Default::default(),
            ctx: egui::Context::default(),
        }
    }

    /// The fixture after Verify: "checksums OK".
    fn checked() -> Fixture {
        let mut f = Fixture::new();
        f.win.verify(&f.ctx, &f.grid, None, Providers::new(&f.registry, &f.names));
        assert_eq!(f.frame(), "checksums OK");
        f
    }

    /// One frame: the state is brought up to date and a check that is due starts. What the chip says then.
    fn frame(&mut self) -> String {
        let providers = Providers::new(&self.registry, &self.names);
        self.win.refresh(&mut self.grid, None, providers);
        self.win.poll(&self.ctx, &mut self.grid, None, providers);
        self.win.recheck_when_quiet(&self.ctx, &self.grid, None, providers);
        self.win.refresh(&mut self.grid, None, providers);
        self.win.status_text(&self.grid)
    }

    fn write(&mut self, at: usize, value: u8) {
        self.grid.commit(Proposal::bytes(&self.grid.image, at, &[value], "edit").unwrap());
    }

    fn pass(&mut self, ms: u64) {
        self.win.recheck.clock += Duration::from_millis(ms);
    }

    /// Frames until the check that is running has answered.
    fn finish(&mut self) -> String {
        for _ in 0..12_000 {
            let text = self.frame();
            if !self.win.busy() {
                return text;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the check did not finish");
    }
}

#[test]
fn an_edit_under_a_block_shows_at_once_and_undoing_it_brings_the_result_back() {
    let mut f = Fixture::checked();
    // Outside every block: the result stands, for the new bytes too.
    f.write(0x30, 7);
    assert_eq!(f.frame(), "checksums OK");
    assert!(f.win.export_state(&f.grid).summary.is_some_and(|s| s.all_ok()));
    assert!(f.win.recheck.edited.is_none(), "nothing to check again");

    // Under the block: changed on the next frame, and no longer a result for the export.
    f.write(0x12, 7);
    assert_eq!(f.frame(), "checksums changed, not checked");
    assert_eq!(f.win.export_state(&f.grid).summary, None);
    let chip = f.win.chip(&f.grid);
    assert_eq!(chip.tone, Tone::Warn);
    assert!(chip.tip.starts_with("Bytes that a checksum block covers, or a stored checksum, have changed"), "{}", chip.tip);
    // More edits, before the first difference and elsewhere, change nothing about that.
    f.write(0x11, 3);
    f.write(0x31, 9);
    assert_eq!(f.frame(), "checksums changed, not checked");

    // Undo back to the checked bytes: the result is there again without a check.
    f.grid.undo();
    f.grid.undo();
    assert_eq!(f.frame(), "checksums changed, not checked", "0x12 is still changed");
    f.grid.undo();
    assert_eq!(f.frame(), "checksums OK");
    assert!(!f.win.busy() && f.win.recheck.edited.is_none());
    f.grid.redo();
    assert_eq!(f.frame(), "checksums changed, not checked");
    f.grid.undo();

    // The stored value itself counts as much as the bytes it covers.
    f.write(0x18, 1);
    assert_eq!(f.frame(), "checksums changed, not checked");
    f.grid.undo();
    assert_eq!(f.frame(), "checksums OK");

    // Other blocks: the old result says nothing about them.
    f.win.file.blocks[0].ranges = vec![(0x10..0x14).into()];
    assert_eq!(f.frame(), "checksums unchecked");
    f.win.file.blocks.clear();
    assert_eq!(f.frame(), "no checksum blocks");
    assert_eq!(f.win.chip(&f.grid).tone, Tone::Quiet);
}

#[test]
fn the_check_starts_by_itself_once_the_edits_have_stopped() {
    let mut f = Fixture::checked();
    f.win.auto_check = true;
    f.write(0x12, 7);
    assert_eq!(f.frame(), "checksums changed, not checked");
    // Edits keep coming: each one starts the wait again.
    for at in 0x13..0x16 {
        f.pass(900);
        assert_eq!(f.frame(), "checksums changed, not checked");
        f.write(at, 1);
        assert_eq!(f.frame(), "checksums changed, not checked");
    }
    f.pass(900);
    assert_eq!(f.frame(), "checksums changed, not checked");
    assert!(!f.win.busy());
    // A second after the last one the check runs, off the frame, and once.
    f.pass(100);
    assert_eq!(f.frame(), "checking checksums…");
    assert_eq!(f.finish(), "checksums: 1 wrong");
    let chip = f.win.chip(&f.grid);
    assert_eq!((chip.tone, chip.tip.as_str()), (Tone::Bad, "Of 1 checksum block: 1 wrong (Sum). Click to open Checksums."));
    assert_eq!(f.grid.image.data()[0x18], 0, "nothing is corrected");
    f.pass(60_000);
    assert_eq!(f.frame(), "checksums: 1 wrong");
    assert!(!f.win.busy());

    // An edit while the check runs ends it without a complaint, and the wait starts again.
    f.write(0x12, 8);
    f.frame();
    f.pass(1000);
    assert_eq!(f.frame(), "checking checksums…");
    f.write(0x12, 9);
    assert_eq!(f.frame(), "checksums changed, not checked");
    assert_eq!(f.win.problem, None);
    f.pass(1000);
    f.frame();
    assert_eq!(f.finish(), "checksums: 1 wrong");

    // Switched off: the state still follows the edits, and nothing is checked.
    f.win.auto_check = false;
    f.write(0x12, 10);
    f.pass(60_000);
    assert_eq!(f.frame(), "checksums changed, not checked");
    assert!(!f.win.busy());
    assert!(f.win.chip(&f.grid).tip.ends_with("Click to open Checksums and verify."));
}

#[test]
fn a_method_of_a_plugin_is_never_run_by_itself() {
    let mut f = Fixture::new();
    f.win.auto_check = true;
    let method = Algorithm::Routine { id: "plugin/sum".into(), params: serde_json::Value::Null };
    f.win.file.blocks.push(Block::new(
        "Theirs",
        method,
        vec![0x20..0x28],
        Storage { offset: 0x28, order: Order::Big, with_complement: false },
    ));
    assert_eq!(f.frame(), "checksums unchecked");
    f.write(0x12, 7);
    f.frame();
    f.pass(60_000);
    assert_eq!(f.frame(), "checksums unchecked");
    assert!(!f.win.busy() && f.win.recheck.edited.is_none());
    // Without that block the same edit is followed by a check, also when nothing was checked before.
    f.win.file.blocks.pop();
    f.write(0x12, 8);
    f.frame();
    f.pass(1000);
    assert_eq!(f.frame(), "checking checksums…");
    assert_eq!(f.finish(), "checksums: 1 wrong");
}

#[test]
fn frames_copy_the_settings_only_when_something_they_hold_changes() {
    let mut f = Fixture::checked();
    f.win.warn_uncovered = true;
    f.frame();
    let built = f.win.settings_builds;
    for _ in 0..5 {
        f.frame();
    }
    // An edit under the block changes the state and nothing the settings hold.
    f.write(0x12, 7);
    assert_eq!(f.frame(), "checksums changed, not checked");
    assert!(f.grid.checksum_guard.is_some());
    assert_eq!(f.win.settings_builds, built);
    f.win.file.blocks[0].ranges = vec![(0x10..0x14).into()];
    f.frame();
    f.frame();
    assert_eq!(f.win.settings_builds, built + 1, "the guard for the changed block");
}
