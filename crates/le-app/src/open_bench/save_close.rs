//! Run real writer opens, edits, version saves and closes on disposable
//! fixtures. Check every close by reacquiring the lock and verifying bytes.
use super::*;
use le_core::edit::Proposal;
use le_core::project::CHECKPOINT_HOPS;

type Editor = Harness<'static, EditorWindow>;

fn time_ms(f: impl FnOnce()) -> f64 {
    let start = Instant::now();
    f();
    start.elapsed().as_secs_f64() * 1000.0
}

fn open(h: &mut Editor, sample: &Sample) {
    assert!(h.state_mut().load_project(ProjectTarget::Open(sample.path.clone())), "{:?}", h.state().project_problem);
    h.step();
    h.render().unwrap();
    h.step();
    assert!(h.state().project.as_ref().unwrap().is_writable());
    assert!(h.state().grid.image.data() == sample.working);
}

fn edit(h: &mut Editor, sample: &mut Sample, trial: usize, grouped: bool) {
    let grid = &mut h.state_mut().grid;
    let offset = trial * 4096;
    sample.working[offset] ^= 0x55;
    let mut proposal = Proposal::bytes(&grid.image, offset, &sample.working[offset..=offset], "Change byte").unwrap();
    if grouped {
        let at = offset + 32;
        sample.working[at] ^= 0x11;
        proposal.patches.extend(Proposal::bytes(&grid.image, at, &sample.working[at..=at], "Second range").unwrap().patches);
        proposal.cells += 1;
    }
    grid.commit(proposal);
}

fn close(h: &mut Editor) -> f64 {
    let ms = time_ms(|| h.state_mut().close_project());
    assert!(h.state().project.is_none(), "{:?}", h.state().project_problem);
    h.state_mut().browser.as_mut().unwrap().wait_for_refresh();
    ms
}

fn check(sample: &Sample, versions: usize, records: usize) {
    let p = Project::open(&sample.path).unwrap();
    assert!(p.is_writable());
    assert!(p.original(0).unwrap() == sample.original && p.working(0).unwrap() == sample.working);
    assert_eq!(p.versions().versions.len(), versions);
    assert_eq!(p.report().recovered_edits, records);
    if records == 0 {
        assert!(p.working_base(0).unwrap() == sample.working);
    }
}

fn save(h: &mut Editor, sample: &mut Sample, trial: usize) {
    open(h, sample);
    edit(h, sample, trial, false);
    assert!(h.state_mut().pass_edits_to_project());
    let ready = trial.is_multiple_of(2);
    if ready {
        h.state().project.as_ref().unwrap().flush().unwrap();
    }
    let props = VersionProps::named(&format!("Version {trial}"));
    let ms = time_ms(|| {
        h.state_mut().project.as_mut().unwrap().save_version(props).unwrap();
    });
    let reload = time_ms(|| h.state_mut().reload_image());
    let closed = close(h);
    let kind = if trial.is_multiple_of(CHECKPOINT_HOPS + 1) { "checkpoint" } else { "delta" };
    let state = if ready { "flushed" } else { "queued" };
    println!("STORE,{kind},{trial},{state},{ms:.3},{reload:.3},{closed:.3}");
    check(sample, trial + 1, 0);
}

#[test]
#[ignore = "creates disposable projects under LT_SAVE_BENCH_PARENT and checks every reopen"]
fn profile_save_close() {
    let Some(parent) = std::env::var_os("LT_SAVE_BENCH_PARENT").map(PathBuf::from) else {
        eprintln!("Set LT_SAVE_BENCH_PARENT to an absolute, writable test folder.");
        return;
    };
    assert!(parent.is_absolute() && parent.is_dir());
    let dir = tempfile::Builder::new().prefix("lt-save-").tempdir_in(parent).unwrap();
    let history = Sample::create(dir.path(), "history", 4 << 20, 16);
    let mut journal = Sample::create(dir.path(), "journal", 4 << 20, 0);
    let mut versions = Sample::create(dir.path(), "versions", 4 << 20, 0);
    let mut h = editor(dir.path());
    let mut records = 0;
    println!("STORE,case,trial,state,save_ms,reload_ms,close_ms");
    for trial in 1..=2 * (CHECKPOINT_HOPS + 1) {
        // Same first two frames and 16 replayed edits as the original outlier.
        for repeat in 0..3 {
            open(&mut h, &history);
            assert_eq!(h.state().project.as_ref().unwrap().report().recovered_edits, 16);
            let ms = close(&mut h);
            println!("STORE,replay,{trial},repeat{repeat},,,{ms:.3}");
        }
        open(&mut h, &journal);
        let state = match trial % 4 {
            0 => "flushed",
            1 => "queued",
            2 => "grouped",
            _ => "view",
        };
        let expected_plot = !h.state().show_plot;
        if state == "view" {
            h.state_mut().show_plot = expected_plot;
        } else {
            edit(&mut h, &mut journal, trial, state == "grouped");
            records += if state == "grouped" { 2 } else { 1 };
            if state == "flushed" {
                assert!(h.state_mut().pass_edits_to_project());
                h.state().project.as_ref().unwrap().flush().unwrap();
            }
        }
        let ms = close(&mut h);
        println!("STORE,edit,{trial},{state},,,{ms:.3}");
        check(&journal, 1, records);
        if state == "view" {
            assert_eq!(Project::open_read_only(&journal.path).unwrap().view_settings().unwrap().plot, expected_plot);
        }
        save(&mut h, &mut versions, trial);
    }
    check(&history, 17, 16);
    assert_eq!(Project::open_read_only(&versions.path).unwrap().verify_versions().unwrap(), 1 + 2 * (CHECKPOINT_HOPS + 1));
    drop(h);
    dir.close().expect("clean up this run's generated projects");
}
