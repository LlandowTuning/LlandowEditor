use super::*;

/// Add a declaration to a disposable copy, exercising real discovery, grant
/// hashes and the worker. Shipped examples stay compatible with older hosts.
fn declare(h: &mut Harness<'static, State>, id: &str) -> CommandKey {
    declare_command(h, id, "find")
}

fn declare_command(h: &mut Harness<'static, State>, id: &str, command: &str) -> CommandKey {
    use std::io::Write;
    let w = &mut h.state_mut().window;
    let path = w.manager.found.iter().find(|f| f.id() == id).unwrap().folder.join("plugin.toml");
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    writeln!(file, "\n[ribbon]\ntitle='Analysis'\n[[ribbon.groups]]\ntitle='Detection'\ncommands=[{{command='{command}',icon='find'}}]")
        .unwrap();
    drop(file);
    w.rescan();
    w.finish_checks();
    let tool = w.tools().into_iter().find(|t| t.id == id).unwrap();
    assert!(tool.ribbon.groups[0].commands[0].label.is_some());
    CommandKey { id: tool.id, hash: tool.hash, command: command.into() }
}

fn invoke(h: &mut Harness<'static, State>, key: &CommandKey) {
    let s = h.state_mut();
    s.window.invoke_tool(&egui::Context::default(), &s.grid, Some(&s.project), key);
}

#[test]
fn a_grant_cannot_authorise_wasm_detector_ribbon_commands() {
    let mut h = harness_with("tool", &["reversed-rows"], |_| {});
    assert!(!h.state().window.has_tools());
    let key = declare(&mut h, "reversed-rows");
    h.state_mut().window.open = false;
    invoke(&mut h, &key);
    assert!(h.state().window.open && h.state().window.document.running.is_none());
    assert!(!h.state().window.tools()[0].granted);
    h.state_mut().window.grant_everything();
    let mut stale = key.clone();
    stale.hash = "old hash".into();
    invoke(&mut h, &stale);
    assert!(h.state().window.document.running.is_none());
    invoke(&mut h, &key);
    assert!(h.state().window.document.running.is_none());
    assert!(h.state().window.document.preview.is_none());
    assert!(h.state().project.pack_list().all(|(p, _)| p.owner.is_none()));
    h.state_mut().window.manager.grants.revoke(&key.id);
    h.state_mut().window.document.preview = None;
    invoke(&mut h, &key);
    assert!(h.state().window.document.running.is_none());
}

#[test]
fn a_tool_with_parameters_opens_the_right_page_without_running() {
    let mut h = harness_with("params-ribbon", &["ff-runs", "map-percent"], |_| {});
    let detector = declare(&mut h, "ff-runs");
    let key = declare_command(&mut h, "map-percent", "add");
    h.state_mut().window.grant_everything();
    h.run();
    click(&mut h, "Find 0xFF runs");
    h.state_mut().grid.select_ranges(vec![0..64]);
    invoke(&mut h, &key);
    h.run();
    h.get_by_label("Percent");
    h.get_by_label("Run");
    let w = &h.state().window;
    assert!(w.document.on_selection && w.document.running.is_none());
    assert_eq!(w.params["percent"], "1");
    assert_eq!(w.manager.found[w.picked].id(), "map-percent");
    // A detector's values are not typed on its page: the button opens the page that says where it runs.
    invoke(&mut h, &detector);
    h.run();
    h.get_by_label("Runs from Maps > Find maps.");
    assert!(h.query_all_by_label("Longer than (bytes)").next().is_none());
    let w = &h.state().window;
    assert!(w.document.running.is_none());
    assert_eq!(w.manager.found[w.picked].id(), "ff-runs");
}

#[test]
fn selection_tracks_the_folder_when_discovery_changes_the_order() {
    let mut h = harness("plugin-identity");
    click(&mut h, "Map percentage");
    click(&mut h, "Enable");
    let w = &mut h.state_mut().window;
    le_ext::examples::install(&w.manager.folder, &["account-demo"]).unwrap();
    w.rescan();
    w.finish_checks();
    assert_eq!(w.manager.found[w.picked].id(), "map-percent");
    assert_eq!(w.command, "add");
    h.run();
    h.get_by_label("Percent");
}

#[test]
fn enabling_a_plugin_with_an_account_requires_sign_in_for_all_of_its_commands() {
    let mut h = harness_with("required-account", &["account-demo"], |_| {});
    assert!(h.query_by_label("Sign in…").is_none());
    assert!(h.query_by_label("Run").is_none());
    click(&mut h, "Enable");
    h.get_by_label("Sign in…");
    assert!(h.query_by_label("Run").is_none());
    assert_eq!(h.state().window.installed(None)[0].status, "Sign in required");
    click(&mut h, "Disable");
    assert!(h.query_by_label("Sign in…").is_none());
    assert_eq!(h.state().window.installed(None)[0].status, "Disabled");
}
