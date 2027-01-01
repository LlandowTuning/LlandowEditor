//! Timings over an existing, stable folder. No injected latency and no index
//! file, writes, project opens or changes to the selected directory.
use super::*;

#[derive(Default)]
struct Timings(Vec<Duration>);

impl Timings {
    fn time<T>(&mut self, f: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let result = f();
        self.0.push(start.elapsed());
        result
    }

    fn report(mut self, name: &str) {
        let first = self.0[0];
        self.0.sort();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        println!(
            "{name}, n={}: first {:.3}, median {:.3}, max {:.3} ms",
            self.0.len(),
            ms(first),
            ms(self.0[self.0.len() / 2]),
            ms(*self.0.last().unwrap())
        );
    }
}

fn measure_index(root: &Path) {
    let mut discovery = Timings::default();
    let mut fresh = Timings::default();
    let mut unchanged = Timings::default();
    for _ in 0..7 {
        let mut index = Index::empty(root);
        let size = fresh.time(|| index.refresh(root)).read;
        assert_ne!(size, 0, "no project summaries found");
        if fresh.0.len() == 1 {
            println!("{size} projects");
        }
        assert!(index.entries.iter().all(|e| e.summary.is_some()));
        let stats = unchanged.time(|| index.refresh(root));
        assert_eq!((stats.projects, stats.read), (size, 0));
        assert_eq!(discovery.time(|| index::find_projects(root)).len(), size);
    }
    discovery.report("directory discovery");
    fresh.report("full refresh");
    unchanged.report("unchanged refresh");
}

fn measure_browser(root: &Path) {
    let mut h = harness(root);
    h.set_size(egui::vec2(1300.0, 700.0));
    crate::tests::settled(&mut h);
    let projects: Vec<_> = h
        .state()
        .0
        .entries()
        .iter()
        .filter(|entry| root.join(&entry.rel_path).join(le_core::project::MANIFEST).is_file())
        .take(8)
        .map(|entry| entry.rel_path.clone())
        .collect();
    assert_eq!(projects.len(), 8, "choose a folder with eight complete projects");
    for windows in [0, 4] {
        h.state_mut().0.open_elsewhere = projects[4..4 + windows].iter().map(|p| root.join(p)).collect();
        let mut first = Timings::default();
        let mut ready = Timings::default();
        let mut cached = Timings::default();
        let mut enter = Timings::default();
        let mut change = Timings::default();
        for i in 0..15 {
            let rel = projects[i % 4].clone();
            let path = root.join(&rel);
            h.state_mut().0.selected = Some(rel);
            h.state_mut().0.forget_facts();
            ready.time(|| {
                first.time(|| h.step());
                wait_for_details(&mut h);
            });
            let facts = h.state().0.preview.facts().unwrap().unwrap();
            assert!(facts.checksum_blocks.is_ok());
            cached.time(|| h.step());
            let action = enter.time(|| h.state().0.route_action(&h.ctx, Action::Open(path.clone())));
            assert!(matches!(action,Action::Open(p) if p == path));
            change.time(|| {
                h.state_mut().0.project_changed(&path);
                h.state_mut().0.wait_for_refresh();
            });
        }
        println!("{windows} other open projects");
        first.report("selection frame");
        ready.report("details ready including frames");
        cached.report("cached frame");
        enter.report("open action routing");
        change.report("one row update including worker");
    }
}

#[test]
#[ignore = "opt-in read-only filesystem timings under LT_BROWSER_BENCH_ROOT"]
fn profile_network_share() {
    let Some(folder) = std::env::var_os("LT_BROWSER_BENCH_ROOT") else {
        eprintln!("Set LT_BROWSER_BENCH_ROOT to an absolute projects folder to run this probe.");
        return;
    };
    let root = PathBuf::from(folder);
    assert!(root.is_absolute() && root.is_dir());
    measure_index(&root);
    measure_browser(&root);
}
