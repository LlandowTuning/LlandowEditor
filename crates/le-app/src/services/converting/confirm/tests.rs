use super::*;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

struct Screen {
    confirm: Confirm,
    answers: Vec<&'static str>,
    sent: usize,
}

fn screen(confirm: Confirm) -> Harness<'static, Screen> {
    let mut h = crate::test_harness().with_size([760., 620.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, s: &mut Screen| match s.confirm.show(ui.ctx(), "Test service") {
            Answer::Open => {}
            Answer::Cancel => s.answers.push("cancel"),
            Answer::Failed(_) => s.answers.push("failed"),
            Answer::Start(What::Files(paths, _), _) => {
                s.sent = paths.len();
                s.answers.push("start");
            }
            Answer::Start(What::Folder(_), _) => s.answers.push("start"),
        },
        Screen { confirm, answers: vec![], sent: 0 },
    );
    h.run_steps(3);
    h
}

fn paths(n: usize) -> Confirm {
    Confirm::files((0..n).map(|i| PathBuf::from(format!("{i}.ols"))).collect(), "projects".into())
}

fn click(h: &mut Harness<'static, Screen>, label: &str) {
    // The screen settles at its new size before anything on it is clicked.
    h.run_steps(3);
    h.get_by_label(label).click();
    h.run_steps(3);
}

const ONE: &str = "I have the right to use and send this file";
const MANY: &str = "I have the right to use and send these files";

#[test]
fn start_needs_the_tick_and_cancel_starts_nothing() {
    let mut h = screen(paths(2));
    h.get_by_label("Import WinOLS projects");
    h.get_by_label("2 files will be sent, 0 bytes in total.");
    h.get_by_label(
        "The whole files are sent to the Test service online conversion service to be converted. They can contain customer \
         details. What happens to them there is covered by that service's own terms.",
    );
    assert!(h.get_by_label("Start").accesskit_node().is_disabled());
    click(&mut h, "Start");
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().answers.is_empty());
    click(&mut h, MANY);
    assert!(h.state().answers.is_empty(), "the tick alone sends nothing");
    click(&mut h, "Cancel");
    assert_eq!(h.state().answers, ["cancel"]);

    let mut h = screen(paths(2));
    click(&mut h, MANY);
    click(&mut h, "Start");
    assert_eq!((h.state().answers.as_slice(), h.state().sent), (["start"].as_slice(), 2));
}

#[test]
fn escape_cancels() {
    let mut h = screen(paths(1));
    h.get_by_label("Import WinOLS project");
    h.get_by_label("0.ols");
    h.get_by_label("1 file will be sent, 0 bytes.");
    h.get_by_label(ONE);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().answers.first(), Some(&"cancel"));
}

#[test]
fn more_than_five_hundred_files_are_asked_about_twice() {
    let mut h = screen(paths(500));
    click(&mut h, MANY);
    click(&mut h, "Start");
    assert_eq!(h.state().sent, 500);

    let mut h = screen(paths(501));
    click(&mut h, MANY);
    click(&mut h, "Start");
    h.get_by_label("Send 501 files?");
    assert!(h.state().answers.is_empty());
    click(&mut h, "Back");
    h.get_by_label("501 files will be sent, 0 bytes in total.");
    click(&mut h, "Start");
    click(&mut h, "Send 501 files");
    assert_eq!((h.state().answers.as_slice(), h.state().sent), (["start"].as_slice(), 501));
}

#[test]
fn a_folder_shows_what_is_skipped_and_ignored_and_offers_no_start_for_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (source, root) = (dir.path().join("Jobs"), dir.path().join("projects"));
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(source.join("empty.ols"), b"").unwrap();
    for name in ["a.kp", "b.csv"] {
        std::fs::write(source.join(name), b"x").unwrap();
    }
    let ctx = egui::Context::default();
    let mut confirm = Confirm::folder(source, root.clone(), &ctx);
    for _ in 0..500 {
        confirm.poll(&ctx).unwrap();
        if !confirm.reading() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let mut h = screen(confirm);
    h.get_by_label("There is nothing to send.");
    h.get_by_label("Skipped: 1 empty.");
    h.get_by_label("2 other files are ignored: 1 .kp map pack, 1 .csv.");
    assert!(h.query_by_label("Start").is_none() && h.query_by_label(MANY).is_none());
    click(&mut h, "Close");
    assert_eq!(h.state().answers, ["cancel"]);
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
}

#[test]
fn skips_and_other_files_are_counted_by_kind() {
    let skips = [Skip::Imported("A".into()), Skip::Imported("B".into()), Skip::TooLarge, Skip::LongPath(300)];
    assert_eq!(counts(skips.iter()), "2 already imported, 1 over 256 MiB, 1 with too long a path");
    let mut plan = Plan::default();
    assert_eq!(ignored(&plan), None);
    for (ext, n) in [("a", 9), ("b", 8), ("c", 7), ("d", 6), ("e", 5), ("f", 4), ("kp", 1), ("", 2)] {
        plan.other.insert(ext.into(), n);
    }
    assert_eq!(ignored(&plan).unwrap(), "42 other files are ignored: 1 .kp map pack, 9 .a, 8 .b, 7 .c, 6 .d, 11 of other kinds.");
    assert_eq!(size_text(1023), "1023 bytes");
    assert_eq!(size_text(1536), "1.5 KiB");
    assert_eq!(size_text(3 << 30), "3.00 GiB");
}
