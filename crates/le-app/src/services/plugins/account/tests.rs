use super::*;

fn manifest(text: &str) -> Manifest {
    Manifest::parse(text).unwrap()
}

const FULL: &str = r#"
id = "full"
name = "Full"
version = "1"
interface = 1
wasm = "f.wasm"
capabilities = ["image.read", "input.read", "net", "install.serial"]
hosts = ["api.example.com", "login.example.com"]

[account]
title = "Example account"
mode = "form"
fields = [{ id = "user", label = "E-mail" }, { id = "pw", label = "Password", secret = true }]

[[settings]]
id = "region"
label = "Region"

[[settings]]
id = "key"
label = "API key"
kind = "secret"

[[services]]
id = "sum"
kind = "checksum"
title = "Example sum"
storage_bytes = 2

[[services]]
id = "conv"
kind = "file-convert"
title = "Example converter"
extensions = ["dmp", "xyz"]

[[commands]]
id = "go"
title = "Go"
"#;

#[test]
fn permissions_explain_hosts_account_settings_and_automatic_services() {
    let lines = acceptance_lines(&manifest(FULL)).join("\n");
    assert!(lines.contains("connect to api.example.com, login.example.com, over HTTPS only"), "{lines}");
    assert!(lines.contains("signs you in to \"Example account\" at api.example.com, login.example.com"), "{lines}");
    assert!(lines.contains("E-mail, Password"), "{lines}");
    assert!(lines.contains("credential store"), "{lines}");
    assert!(lines.contains("settings you fill in: Region, API key"), "{lines}");
    assert!(
        lines.contains(
            "checksum service \"Example sum\" is called by the editor when a project that uses it is verified, corrected or exported"
        ),
        "{lines}"
    );
    assert!(
        lines.contains(
            "file-convert service \"Example converter\" is called by the editor when you open or import a file of type .dmp, .xyz"
        ),
        "{lines}"
    );
    assert!(lines.contains("without asking you each time"), "{lines}");
    assert!(lines.contains("Enabling this plugin allows all listed permissions"), "{lines}");
}

#[test]
fn a_plain_plugin_gets_only_the_lines_that_apply() {
    let plain = manifest(
        "id = \"p\"\nname = \"P\"\nversion = \"1\"\ninterface = 1\nwasm = \"p.wasm\"\ncapabilities = [\"log\"]\n\n[[commands]]\nid = \"go\"\ntitle = \"Go\"\n",
    );
    let lines = acceptance_lines(&plain).join("\n");
    assert!(!lines.contains("connect to") && !lines.contains("signs you in") && !lines.contains("without asking"), "{lines}");
    assert!(lines.contains("run manually by default"));
}

#[test]
fn account_drafts_stay_in_one_window_and_reset_on_permission_or_plugin_changes() {
    let m = manifest(FULL);
    let mut window = PluginsWindow::detached();
    let mut other = PluginsWindow::detached();
    window.prepare_forms(&m);
    window.forms.form.insert("user".into(), "sample".into());
    window.open_settings(&m);
    window.forms.edits.insert("region".into(), "EU".into());
    window.swap_manager(&mut other);
    other.prepare_forms(&m);
    assert!(other.forms.form.is_empty() && other.forms.configuring.is_none());
    window.swap_manager(&mut other);
    window.prepare_forms(&m);
    assert_eq!(window.forms.form["user"], "sample");
    assert_eq!(window.forms.edits["region"], "EU");
    window.save_grants("Permissions changed".into());
    window.prepare_forms(&m);
    assert!(window.forms.form.is_empty() && window.forms.edits.is_empty());
    window.forms.form.insert("user".into(), "sample".into());
    let mut different = m.clone();
    different.id = "another".into();
    window.prepare_forms(&different);
    assert!(window.forms.form.is_empty());
}

#[test]
fn narrow_account_form_keeps_fields_and_settings_actions_inside_the_pane() {
    use crate::theme::{self, ThemeKind};
    use egui_kittest::{Harness, kittest::Queryable};
    let mut window = PluginsWindow::detached();
    let m = manifest(FULL);
    window.manager.grants.grant(&m, "package", &m.requested());
    let mut h = Harness::builder().with_size([295., 820.]).with_pixels_per_point(1.25).with_context_setup(theme::apply).build_ui_state(
        move |ui, window: &mut PluginsWindow| {
            crate::kit::detail_section(ui, Some(icon::PERSON), "Account", |ui| window.account_ui(ui, &m, "package"));
            crate::kit::detail_section(ui, Some(icon::SETTINGS), "Settings", |ui| window.settings_ui(ui, &m));
        },
        window,
    );
    theme::apply_look(&h.ctx, ThemeKind::Light, 18.);
    h.run();
    h.get_by_label("Configure…").click();
    h.run();
    h.run();
    for label in ["E-mail", "Password", "Sign in…", "Region", "API key", "Save settings", "Cancel", "Forget settings"] {
        let rect = h.get_by_label(label).rect();
        assert!(h.ctx.content_rect().contains_rect(rect), "{label} is outside the pane at {rect:?}");
    }
    #[cfg(feature = "render-tests")]
    {
        let out = std::env::var_os("LT_RENDER_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        h.render().unwrap().save(out.join("plugin-settings-narrow.png")).unwrap();
    }
    h.get_by_label("Forget settings").click();
    h.run();
    h.get_by_label("No").click();
    h.run();
    assert!(!h.state().forms.confirm_forget);
}

fn queued_reply(plugin_id: &str, op: Op) -> Job {
    let result = br#"{"state":"signed_in","session":"in-memory","account":"Test user"}"#.to_vec();
    let rx = Background::finished(Ok(ServiceAnswer { result: Some(result), ..Default::default() }));
    Job { plugin_id: plugin_id.into(), hash: "package".into(), op, cancel: Arc::new(AtomicBool::new(false)), rx }
}

#[test]
fn lock_discards_queued_sign_in_and_poll_successes_but_keeps_status_and_sign_out() {
    for op in [Op::SignIn, Op::Poll] {
        let mut window = PluginsWindow::detached();
        let m = manifest(FULL);
        window.manager.grants.grant(&m, "package", &m.requested());
        window.manager.found.push(le_ext::Found { folder: Default::default(), manifest: Ok(m), hash: "package".into(), wasm: None });
        let job = queued_reply("full", op);
        let cancel = job.cancel.clone();
        window.manager.acct.jobs = vec![job, queued_reply("other", Op::Status), queued_reply("another", Op::SignOut)];

        window.lock();
        assert!(cancel.load(Ordering::SeqCst));
        let remaining = &window.manager.acct.jobs;
        assert_eq!(remaining.iter().map(|j| j.op).collect::<Vec<_>>(), [Op::Status, Op::SignOut]);
        assert!(remaining.iter().all(|j| !j.cancel.load(Ordering::SeqCst)));
        window.pump(&egui::Context::default());
        assert!(window.manager.env.session("full").unwrap().is_none());
    }
}

#[test]
fn account_requires_full_enablement_and_waiting_can_be_cancelled() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut m = manifest(FULL);
    let account = m.account.as_mut().unwrap();
    account.mode = AccountMode::Browser;
    account.fields.clear();
    let mut h = Harness::builder().with_size([295., 450.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (window, m): &mut (PluginsWindow, Manifest)| {
            crate::kit::detail_section(ui, Some(icon::PERSON), "Account", |ui| window.account_ui(ui, m, "package"));
        },
        (PluginsWindow::detached(), m),
    );
    h.run();
    assert!(h.query_by_label("Sign in…").is_none());
    h.get_by_label("Enable this plugin to sign in.");
    // A legacy entry with network access but another permission missing
    // cannot be used to start a sign-in.
    let (window, m) = h.state_mut();
    window.manager.grants.grant(m, "package", &m.requested());
    window.manager.grants.grants.get_mut(&m.id).unwrap().capabilities.remove(&Capability::ImageRead);
    h.run();
    assert!(h.query_by_label("Sign in…").is_none());
    let (window, m) = h.state_mut();
    window.manager.grants.grant(m, "package", &m.requested());
    h.run();
    h.get_by_label("Sign in…");
    h.get_by_label_contains("login.example.com");
    let cancel = Arc::new(AtomicBool::new(false));
    h.state_mut().0.manager.acct.flow = Some(Flow {
        plugin_id: "full".into(),
        hash: "package".into(),
        title: "Example account".into(),
        host: Some("login.example.com".into()),
        user_code: Some("ABCD-1234".into()),
        poll_seconds: 10,
        resume: "internal".into(),
        started: Instant::now(),
        next_poll: Instant::now(),
        cancel: cancel.clone(),
    });
    h.run();
    assert!(h.query_by_label("Sign in…").is_none());
    h.get_by_label("ABCD-1234");
    h.state_mut().0.manager.acct.jobs = vec![queued_reply("full", Op::Poll), queued_reply("other", Op::SignIn)];
    h.get_by_label("Cancel").click();
    h.run();
    assert!(cancel.load(Ordering::SeqCst));
    let jobs = &h.state().0.manager.acct.jobs;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].plugin_id, "other");
    h.get_by_label("Sign in…");
    let session = le_ext::Session::new("in-memory".into(), "Test user".into(), None).unwrap();
    h.state().0.manager.env.set_session("full", session).unwrap();
    h.run();
    h.get_by_label("Signed in as Test user");
    h.get_by_label("Sign out");
    assert!(h.query_by_label_contains("in-memory").is_none());
}
