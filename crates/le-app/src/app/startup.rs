use crate::app::launch;
use crate::*;

pub(crate) fn read_binary(path: &std::path::Path) -> Result<Vec<u8>, String> {
    match le_core::project::fsio::read_bounded(path, 64 << 20) {
        Ok(bytes) if bytes.is_empty() => Err(format!("{} is empty", path.display())),
        Ok(bytes) => Ok(bytes),
        Err(error) => Err(format!("Cannot read {}. {error}", path.display())),
    }
}

/// The packaged Windows editor has no console at this point. Keep the
/// same diagnostic as an open handled by an existing Workspace.
pub(crate) fn startup_binary(path: &std::path::Path, report: impl FnOnce(&str)) -> Option<Vec<u8>> {
    read_binary(path).inspect_err(|reason| report(reason)).ok()
}

fn startup_problem(title: &str, reason: &str) {
    let _ = rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title(title).set_description(reason).show();
}

/// Explorer passes just the selected paths. Keep command-line option errors
/// and scripted benchmarks on stderr, without a modal dialog.
fn startup_args(argv: impl IntoIterator<Item = String>, declared: &[&str], report: impl FnOnce(&str)) -> Result<super::args::Args, String> {
    let mut files_only = true;
    let argv = argv.into_iter().inspect(|arg| files_only &= !arg.starts_with("--"));
    parse_args(argv, declared).inspect_err(|reason| {
        if files_only {
            report(reason);
        }
    })
}

pub(crate) fn run_app(extensions: Vec<Box<dyn ExtensionFactory>>) -> eframe::Result {
    let process_start = Instant::now();
    // The projects this process creates and saves say which build wrote them.
    // le-app knows the app's version; le-core does not.
    le_core::project::WrittenBy::register(le_core::project::WrittenBy::new("LlandowEditor", crate::BUILD));
    keep_crash_log();
    // Windows runs this from Installed apps. Nothing else of the editor starts.
    #[cfg(all(windows, target_arch = "x86_64"))]
    if std::env::args().nth(1).as_deref() == Some(updates::UNINSTALL) {
        if let Err(problem) = updates::uninstall() {
            startup_problem("LlandowEditor", &problem);
        }
        return Ok(());
    }
    let declared: Vec<&'static str> = extensions.iter().flat_map(|f| f.options().iter().copied()).collect();
    let report_open = |reason: &str| startup_problem("LlandowEditor — Cannot open file", reason);
    let args = match startup_args(std::env::args().skip(1), &declared, report_open) {
        Ok(a) => a,
        Err(e) => {
            let extra: String = declared.iter().map(|flag| format!(" [{flag} VALUE]")).collect();
            eprintln!(
                "{e}\nusage: llandoweditor [file.bin | PROJECT.ltproj ...] [--new-project PROJECT.ltproj] [--size-mib N] [--no-vsync]{extra}"
            );
            std::process::exit(2);
        }
    };

    let load_start = Instant::now();
    let request = match launch::Request::from_args(&args) {
        Ok(request) => request,
        Err(e) => {
            eprintln!("{e}");
            if args.path.is_some() && args.bench.is_none() {
                report_open(&e.to_string());
            }
            std::process::exit(2);
        }
    };
    let mut inbox = match launch::route(&args, &request) {
        Ok(launch::Route::Delivered) => {
            // The open editor can be the one from before a download installed this copy.
            #[cfg(all(windows, target_arch = "x86_64"))]
            if let Some(notice) = updates::Launch::installed_while_open() {
                let _ = rfd::MessageDialog::new().set_title("LlandowEditor update").set_description(notice).show();
            }
            return Ok(());
        }
        Ok(launch::Route::Start(inbox)) => inbox,
        Err(e) => {
            eprintln!("{e}");
            startup_problem("LlandowEditor Workspace", &e.to_string());
            std::process::exit(1);
        }
    };
    let (pending_project, path, additional) = match request {
        launch::Request::Workspace => (None, None, vec![]),
        launch::Request::Binary(path) if crate::project::ltpack::is_pack(&path) => (Some(ProjectTarget::Pack(path)), None, vec![]),
        launch::Request::Binary(path) => (None, Some(path), vec![]),
        launch::Request::Create { root, bin } => (Some(ProjectTarget::Create { root, bin }), None, vec![]),
        launch::Request::Projects(paths) => {
            let mut paths = paths.into_iter();
            (paths.next().map(ProjectTarget::Open), None, paths.collect())
        }
    };
    let start_screen = pending_project.is_none() && path.is_none() && args.bench.is_none() && !args.size_given;
    // A project is read after the launch check; this placeholder is never shown.
    let (bytes, source) = match &path {
        Some(p) => {
            let bytes = startup_binary(p, |reason| {
                eprintln!("{reason}");
                if args.bench.is_none() {
                    report_open(reason);
                }
            })
            .unwrap_or_else(|| std::process::exit(1));
            (bytes, p.display().to_string())
        }
        None if pending_project.is_some() || start_screen => (vec![0], String::new()),
        None => (synthetic_image(args.size_mib << 20, 0x4C54_4544), format!("synthetic {} MiB", args.size_mib)),
    };
    let image = Image::new(bytes);
    let load_ms = load_start.elapsed().as_secs_f64() * 1e3;

    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LlandowEditor")
            // The app draws its own title bar, with the ribbon in it.
            .with_decorations(false)
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 360.0]),
        ..Default::default()
    };
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../../../packaging/icons/icon-256.png")) {
        options.viewport = options.viewport.with_icon(icon);
    }
    if args.bench.is_some() {
        // An occluded or minimised window is not painted, which would stall the scripted run.
        options.viewport = options.viewport.with_always_on_top();
    } else if let Some(place) = crate::app::settings::Settings::load().window {
        // Where it was left: the size and whether maximised always, the position only
        // while that part of the desktop is still on a screen.
        options.viewport = options.viewport.with_inner_size(place.open_size()).with_maximized(place.maximized);
        if let Some(pos) = place.pos.filter(|_| place.title_bar_px().is_some_and(crate::app::graphics::on_a_screen)) {
            options.viewport = options.viewport.with_position(pos);
        }
    }
    // On Windows, draw with Direct3D 12 only. Left to choose, the renderer takes an
    // OpenGL driver ahead of Direct3D's software renderer, and on a graphics card with
    // no Direct3D 12 (a virtual machine, an old card) that OpenGL path shows a black
    // window. Direct3D 12 always starts: on the card, or else in software.
    // WGPU_BACKEND in the environment still overrides this.
    #[cfg(windows)]
    if std::env::var_os("WGPU_BACKEND").is_none()
        && let eframe::egui_wgpu::WgpuSetup::CreateNew(new) = &mut options.wgpu_options.wgpu_setup
    {
        new.instance_descriptor.backends = eframe::wgpu::Backends::DX12;
    }
    if !args.vsync {
        options.wgpu_options.surface.present_mode = eframe::wgpu::PresentMode::AutoNoVsync;
    }
    // OpenGL where no graphics card has Direct3D 12, or when asked for: see crate::app::graphics::Route.
    let route = crate::app::graphics::route();
    if route == crate::app::graphics::Route::OpenGl {
        options.renderer = eframe::Renderer::Glow;
        options.glow_options.vsync = args.vsync;
    }

    let heartbeat = Arc::new(AtomicU64::new(0));
    if let Some(out) = args.bench.clone() {
        // Watchdog: if no frame is painted for 10 s the window is hidden or the app is stuck.
        // Fail loudly instead of hanging whatever started the benchmark.
        let beat = heartbeat.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let now = process_start.elapsed().as_millis() as u64;
                let last = beat.load(Ordering::Relaxed);
                if now.saturating_sub(last) > 10_000 {
                    let msg = format!(
                        "{{ \"error\": \"no frame painted for 10 s (window hidden, minimised or occluded?)\", \"last_frame_ms\": {last} }}
"
                    );
                    let _ = std::fs::write(&out, msg);
                    std::process::exit(3);
                }
            }
        });
    }

    let (ungated, extension_options) = (args.ungated, args.extension_options.clone());
    let benchmarking = args.bench.is_some();
    let grid = HexGrid::new(image);
    let vsync = args.vsync;
    let bench = args.bench.map(Bench::new);
    // The same launches that check for updates. A newer editor is installed and
    // started in place of this one before anything opens.
    let checks_updates = updates::edition(&extensions) == Some("open") && !benchmarking && !ungated && !args.size_given;
    if checks_updates {
        let notice = match updates::before_opening("open") {
            updates::Launch::Continue => None,
            updates::Launch::Restart { path, version } => {
                // The replacement must be able to take ownership immediately.
                // Its command line repeats this launch. Queued opens stay on disk.
                drop(inbox.take());
                match updates::restart(&path, &version) {
                    Ok(()) => return Ok(()),
                    Err(e) => Some(e),
                }
            }
            updates::Launch::Installed { path, from } => {
                drop(inbox.take());
                #[cfg(all(windows, target_arch = "x86_64"))]
                match updates::start_installed(&path, &from) {
                    Ok(()) => return Ok(()),
                    Err(e) => Some(e),
                }
                #[cfg(not(all(windows, target_arch = "x86_64")))]
                {
                    let _ = (path, from);
                    None
                }
            }
            updates::Launch::Quit(why) => Some(why),
        };
        if let Some(notice) = notice {
            let _ = rfd::MessageDialog::new().set_title("LlandowEditor update").set_description(notice).show();
            return Ok(());
        }
    }
    // Marks this copy as running until the window closes, so a hard crash is
    // noticed at the next start. Not for the scripted benchmark, which may exit hard.
    let _running = if bench.is_none() { crate::services::feedback::RunMarker::start() } else { None };
    let updates = Arc::new(updates::Session::default());
    let startup_updates = updates.clone();
    // Only the open editor has this list.
    if checks_updates {
        updates.refresh_extensions();
    }
    let started = eframe::run_native(
        "llandoweditor",
        options,
        Box::new(move |cc| {
            let app_created_ms = process_start.elapsed().as_secs_f64() * 1e3;
            // Ctrl++ and Ctrl+- change values (WinOLS keys), not the zoom.
            cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
            theme::apply(&cc.egui_ctx);
            // A failed start is not fatal: the editor opens without that extension and says so.
            let config_dir = crate::app::settings::config_dir();
            // What plugins and extensions may be told about this installation, and where their
            // settings and sessions are kept (the operating system's credential store for secrets).
            let environment = Arc::new(le_ext::Environment::new(
                Arc::new(le_ext::secrets::OsSecretStore::system()),
                config_dir.as_ref().map(|d| d.join(le_ext::env::FILE_NAME)),
                le_ext::Identity::system(config_dir.as_deref()),
            ));
            let serial = environment.identity().serial().map(|s| (s.to_string(), environment.identity().serial_note().map(str::to_string)));
            let launch = crate::services::extensions::Launch {
                dir: config_dir.as_deref(),
                ungated,
                bench: benchmarking,
                egui_ctx: &cc.egui_ctx,
                client_build: crate::BUILD,
                options: &extension_options,
                env: &environment,
            };
            let mut plugins = crate::services::plugins::PluginsWindow::default();
            // A cached companion cannot change the editor's release channel.
            let edition = updates::edition(&extensions);
            if edition == Some("open") && !benchmarking && !ungated && !args.size_given {
                for factory in startup_updates.cached_extensions() {
                    plugins.register_companion(factory);
                }
            }
            let immediate = plugins.register_connections(extensions, ungated || benchmarking);
            let (account, registry) = crate::services::extensions::start(immediate, &launch);
            // What the window is drawn with: on a computer with no working 3D graphics it is drawn in software.
            let drawing =
                cc.wgpu_render_state.as_ref().map(|state| crate::app::graphics::Drawing::of(&state.adapter.get_info())).or_else(|| {
                    use eframe::glow::HasContext as _;
                    // SAFETY: the context is current on this thread while the app is being created.
                    cc.gl
                        .as_ref()
                        .map(|gl| crate::app::graphics::Drawing::of_gl(&unsafe { gl.get_parameter_string(eframe::glow::RENDERER) }))
                });
            if drawing.as_ref().is_some_and(|d| d.is_opengl()) {
                crate::app::graphics::fit_borderless_windows();
            }
            let start_problem = registry
                .problem()
                .or_else(|| drawing.as_ref().filter(|d| d.software).map(|_| crate::app::graphics::SOFTWARE_NOTE.to_string()));
            let application = crate::app::application::Application::new(
                crate::app::settings::service_data_dir().map(|d| d.join(le_services::queue::FILE_NAME)),
            );
            if let Some(account) = account {
                application.attach(account, &cc.egui_ctx);
            }
            // Asked before anything can save: a first install has no settings file.
            let file = crate::app::settings::config_dir().map(|d| d.join("settings.json"));
            let used_before = file.as_ref().is_some_and(|f| f.exists());
            let mut settings = crate::app::settings::Settings::load();
            // Saving at once copies an unreadable file aside, so the note about it is true.
            if settings.prune_recent() || settings.unreadable_now {
                settings.save();
            }
            // A scripted run leaves the notice for the next real start.
            let updated = (!benchmarking)
                .then(|| {
                    crate::whats_new::at_start(&mut settings, used_before, crate::BUILD, |s| crate::whats_new::store(s, file.as_deref()))
                })
                .flatten();
            prefs_ui::apply(&cc.egui_ctx, &settings);
            // The scripted run drives the root grid, including with a real fixture path.
            let workspace = !benchmarking && (start_screen || pending_project.is_some() || path.is_some());
            let (pending_project, welcome, restore_cursor) = session_start(&settings, pending_project, start_screen);
            let mut timing = Timing::new(process_start, vsync);
            timing.load_ms = (!source.is_empty()).then_some(load_ms);
            timing.app_created_ms = app_created_ms;
            timing.heartbeat = heartbeat;
            timing.bench = bench;
            plugins.extensions = registry;
            plugins.set_environment(environment);
            plugins.start_discovery(&cc.egui_ctx);
            // Every release build checks: there is no setting that turns updates off.
            if !benchmarking
                && !ungated
                && !args.size_given
                && let Some(edition) = edition
            {
                startup_updates.start(&cc.egui_ctx, edition, plugins.plugin_folder());
            }
            let mut app = EditorWindow::new(&cc.egui_ctx, grid, settings, timing, application, plugins);
            app.source = source;
            app.project_problem =
                start_problem.or_else(|| app.settings.unreadable_now.then(|| crate::app::settings::UNREADABLE_NOTE.to_string()));
            // A failed deferred open must leave the user at Start, never in the placeholder image.
            if !start_screen && pending_project.is_none() {
                app.screen = Screen::Editor;
            }
            app.session.pending_project = pending_project;
            app.session.restore_cursor = restore_cursor;
            if welcome {
                app.workspace.open_welcome(&cc.egui_ctx);
            }
            app.shell.about = about_ui::AboutUi { serial, drawing, ..Default::default() };
            app.shell.whats_new.notice = updated;
            app.shell.feedback = crate::services::feedback::FeedbackUi::new(&app.settings);
            let mut desktop = if workspace { windows::Windows::with_workspace(app) } else { windows::Windows::new(app) };
            desktop.accept_launches(inbox, additional);
            Ok(Box::new(desktop))
        }),
    );
    updates.finish(started.is_ok());
    // OpenGL could not start (no driver for it, or too old a one): start again with the
    // usual renderer, which always starts. This process cannot open a second window itself.
    if started.is_err() && route == crate::app::graphics::Route::OpenGl {
        drop(_running);
        let again = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe)
                .args(std::env::args_os().skip(1))
                .env(crate::app::graphics::ROUTE_VAR, crate::app::graphics::USUAL)
                .spawn()
        });
        if again.is_ok() {
            return Ok(());
        }
    }
    started
}

/// The release build has no console, so a panic would leave no trace: write
/// it, with where it happened and a backtrace, to `crash.log` in the settings
/// folder (newest last), then let it go on as before.
pub(crate) fn keep_crash_log() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(dir) = crate::app::settings::config_dir() {
            let _ = std::fs::create_dir_all(&dir);
            let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let trace = std::backtrace::Backtrace::force_capture();
            let entry = format!("--- crash at {when} (seconds since 1970), build {}\n{info}\n{trace}\n", crate::BUILD);
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log")) {
                use std::io::Write;
                let _ = f.write_all(entry.as_bytes());
            }
            // And keep it as a crash report, for the user to send at the next start,
            // unless a guard around an extension is about to catch it: the editor carries on.
            if !crate::services::extensions::in_extension_call() {
                crate::services::feedback::keep_crash(info, &trace.to_string());
            }
        }
        previous(info);
    }));
}

/// Return the project, whether to show the welcome screen and the cursor to restore.
/// Direct opens and scripted runs already have a destination.
pub(crate) fn session_start(
    settings: &crate::app::settings::Settings,
    pending: Option<ProjectTarget>,
    start_screen: bool,
) -> (Option<ProjectTarget>, bool, Option<usize>) {
    if !start_screen || pending.is_some() {
        return (pending, false, None);
    }
    if settings.restore_last
        && let Some((root, cursor)) = settings.session()
    {
        return (Some(ProjectTarget::Open(root)), false, Some(cursor));
    }
    (None, !settings.hide_welcome, None)
}

#[cfg(test)]
mod tests {
    use super::startup_args;

    #[test]
    fn rejected_explorer_selections_explain_how_to_open_the_files() {
        for (paths, action) in [
            (vec!["one.bin", "two.bin"], "one binary file at a time"),
            (vec!["one.bin", "two.ltproj"], "select only .ltproj folders"),
            (vec!["example.LTPLUGIN"], "install the .ltplugin file through Plugins"),
            (vec!["one.ltproj", "example.ltplugin"], "through Plugins"),
        ] {
            let mut message = String::new();
            let error = startup_args(paths.into_iter().map(String::from), &[], |reason| message = reason.to_owned()).err().unwrap();
            assert_eq!(message, error);
            assert!(message.contains(action), "{message}");
        }
    }

    #[test]
    fn valid_paths_and_command_line_errors_do_not_show_an_open_dialog() {
        let parse =
            |argv: &[&str]| startup_args(argv.iter().copied().map(String::from), &[], |reason| panic!("Unexpected dialog: {reason}"));
        assert!(parse(&["one.bin"]).is_ok());
        assert!(parse(&["one.ltproj", "two.ltproj"]).is_ok());
        assert!(parse(&["--unknown"]).is_err());
        assert!(parse(&["--bench", "out.json", "one.bin", "two.bin"]).is_err());
    }
}
