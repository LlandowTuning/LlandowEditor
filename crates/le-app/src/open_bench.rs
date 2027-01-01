//! Opt-in project lifecycle measurements. Only projects created inside this
//! run's temporary directory are opened for writing.
use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;
use egui_kittest::Harness;
use le_core::project::{CACHE_DIR, Project, VersionProps};

use crate::{EditorWindow, ProjectTarget, Screen, browser};

mod save_close;

struct Sample {
    path: PathBuf,
    original: Vec<u8>,
    working: Vec<u8>,
    edits: usize,
    cache: PathBuf,
}

impl Sample {
    fn create(parent: &Path, name: &str, len: usize, edits: usize) -> Self {
        let path = parent.join(format!("{name}.ltproj"));
        let original = le_core::synthetic_image(len, 1234);
        let mut project = Project::create(&path, name, original.clone()).unwrap();
        // Only this freshly generated import needs the read-only flag cleared
        // so Windows can clean up the fixture even on a failed assertion.
        #[cfg(windows)]
        {
            let file = path.join("elements").join(format!("{}.bin", project.manifest().elements[0].element_id));
            let mut permissions = file.metadata().unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false, reason = "Windows-only cleanup of this generated file")]
            permissions.set_readonly(false);
            std::fs::set_permissions(file, permissions).unwrap();
        }
        let mut working = original.clone();
        for i in 0..edits {
            let offset = i * 8192;
            working[offset] ^= 0x55;
            project.write(0, offset as u64, &working[offset..=offset]).unwrap();
            project.save_version(VersionProps::named(&format!("Edit {i}"))).unwrap();
        }
        for i in 0..edits {
            let offset = i * 8192 + 1;
            working[offset] ^= 0xaa;
            project.write(0, offset as u64, &working[offset..=offset]).unwrap();
        }
        project.flush().unwrap();
        let element = &project.manifest().elements[0].element_id;
        let base = &project.versions().working_base_version_id;
        let cache = path.join(CACHE_DIR).join("versions").join(base).join(format!("{element}.bin"));
        Self { path, original, working, edits, cache }
    }

    fn measure(&self, h: &mut Harness<'_, EditorWindow>, case: &str, trial: usize) {
        if case == "rebuild" && self.cache.try_exists().unwrap() {
            std::fs::remove_file(&self.cache).unwrap();
        }
        if case == "cached" && !self.cache.try_exists().unwrap() {
            // Model a full cache left by an earlier build. Seed it outside
            // the timing window, without including the uncommitted edits.
            let mut saved = self.working.clone();
            for i in 0..self.edits {
                saved[i * 8192 + 1] ^= 0xaa;
            }
            std::fs::create_dir_all(self.cache.parent().unwrap()).unwrap();
            std::fs::write(&self.cache, saved).unwrap();
        }
        let target = ProjectTarget::Open(self.path.clone());
        let start = Instant::now();
        assert!(h.state_mut().load_project(target), "{:?}", h.state().project_problem);
        let loaded = Instant::now();
        h.step();
        let drawn = Instant::now();
        let frame = h.render().expect("render the editor");
        let rendered = Instant::now();
        h.step();
        let next = Instant::now();
        let app = h.state();
        let p = app.project.as_ref().unwrap();
        assert!(app.screen == Screen::Editor && p.is_writable());
        assert_eq!(p.versions().versions.len(), self.edits + 1);
        assert_eq!(p.report().recovered_edits, self.edits);
        assert!(app.grid.image.baseline() == self.original && app.grid.image.data() == self.working);
        assert!(frame.width() > 0 && frame.height() > 0);
        let grid_ms = app.timing.load_ms.unwrap();
        let closing = Instant::now();
        h.state_mut().close_project();
        let closed = Instant::now();
        assert!(h.state().project.is_none());
        let ms = |end: Instant, begin| end.duration_since(begin).as_secs_f64() * 1000.0;
        println!(
            "OPEN,{case},{trial},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3}",
            grid_ms,
            ms(loaded, start),
            ms(drawn, loaded),
            ms(rendered, drawn),
            ms(rendered, start),
            ms(next, rendered),
            ms(closed, closing),
        );
        h.state_mut().browser.as_mut().unwrap().wait_for_refresh();
    }
}

#[test]
#[ignore = "creates disposable projects under LT_OPEN_BENCH_PARENT and renders through wgpu"]
fn profile_open_to_frame() {
    let Some(parent) = std::env::var_os("LT_OPEN_BENCH_PARENT").map(PathBuf::from) else {
        eprintln!("Set LT_OPEN_BENCH_PARENT to an absolute, writable test folder.");
        return;
    };
    assert!(parent.is_absolute() && parent.is_dir());
    let dir = tempfile::Builder::new().prefix("lt-open-").tempdir_in(parent).unwrap();
    let small = Sample::create(dir.path(), "small", 4096, 0);
    let large = Sample::create(dir.path(), "large", 4 << 20, 0);
    let history = Sample::create(dir.path(), "history", 4 << 20, 16);
    let mut h = editor(dir.path());
    println!("OPEN,case,trial,through_grid_ms,load_ms,ui_ms,render_ms,total_ms,next_frame_ms,close_ms");
    for trial in 1..=9 {
        small.measure(&mut h, "small", trial);
        large.measure(&mut h, "large", trial);
        history.measure(&mut h, "rebuild", trial);
        history.measure(&mut h, "reopen", trial);
        history.measure(&mut h, "cached", trial);
    }
    drop(h);
    dir.close().expect("remove this run's temporary projects");
}

fn editor(root: &Path) -> Harness<'static, EditorWindow> {
    let mut app = crate::tests::app(&egui::Context::default());
    app.screen = Screen::Start;
    app.settings.projects_root = Some(root.to_owned());
    app.browser = Some(browser::Browser::new(app.settings.projects_root.clone(), None, browser::default_columns(), None, false));
    app.browser.as_mut().unwrap().wait_for_refresh();
    // Snapshot tests prefer a software rasterizer. Use the desktop adapter
    // for timings, and record the selected device alongside the samples.
    let mut setup = eframe::egui_wgpu::WgpuSetup::without_display_handle();
    if cfg!(windows)
        && std::env::var_os("WGPU_BACKEND").is_none()
        && let eframe::egui_wgpu::WgpuSetup::CreateNew(new) = &mut setup
    {
        new.instance_descriptor.backends = eframe::wgpu::Backends::DX12;
    }
    let state = egui_kittest::wgpu::create_render_state(setup, Default::default());
    let info = state.adapter.get_info();
    println!("Rendering on {} ({:?})", info.name, info.backend);
    let mut h = crate::test_harness()
        .renderer(egui_kittest::wgpu::WgpuTestRenderer::from_render_state(state))
        .with_size([1200.0, 800.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, app: &mut EditorWindow| app.frame(ui, None), app);
    h.run();
    h.render().expect("warm up the graphics adapter");
    h
}
