use super::*;

fn enable_all(s: &mut State) {
    s.window.grant_everything();
    let manager = &mut s.window.manager;
    for f in &manager.found {
        let m = f.manifest.as_ref().unwrap();
        for c in &m.commands {
            if le_ext::trust::eligible_detector(m, &c.id) {
                manager.grants.set_offers_maps(m, &f.hash, &c.id, true).unwrap();
            }
        }
    }
    manager.grants.save(manager.grants_file.as_ref().unwrap()).unwrap();
}

fn find_maps(h: &mut Harness<'static, State>) {
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    s.window.open = false;
    s.window.want_detect(&ctx, &s.grid, Some(&s.project));
    for _ in 0..500 {
        h.step();
        if h.query_by_label("Sync map packs").is_some() {
            h.run();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("No map review for the checked plugin");
}

#[test]
fn a_granted_detector_supplies_maps_only_on_explicit_search() {
    let mut h = harness("plugin-scan");
    assert!(h.state().window.manager.scan_commands().is_empty());
    assert!(!h.state().window.can_detect());
    h.state_mut().window.grant_everything();
    h.run();
    assert!(h.state().window.can_detect());
    assert!(!h.state().window.is_running());
    let choices = h.state().window.detect_options();
    assert_eq!(choices.len(), 1, "ordinary plugin commands are not map providers");
    assert_eq!(choices[0].id, "wasm:ff-runs/find");
    assert!(!choices[0].online && choices[0].selection);
    // Find maps runs the complete element with the command's defaults,
    // independently of the plugin window's manual controls.
    h.state_mut().window.params.insert("min".into(), "500".into());
    h.state_mut().grid.select_ranges(vec![0x200..0x210]);
    find_maps(&mut h);
    assert!(ff_pack(&h).is_none());
    h.get_by_label("Sync map packs").click();
    wait(&mut h);
    let pack = ff_pack(&h).unwrap();
    assert_eq!(pack.maps.len(), 1);
    assert_eq!(pack.maps[0].address, 0x1000);
    assert!(pack.maps[0].potential);
    assert_eq!(h.state().grid.changes.len(), 1);
    h.state_mut().grid.undo();
    h.run();
    assert!(ff_pack(&h).is_none());
}

#[test]
fn old_opening_preferences_cannot_start_a_scan_or_preserve_a_revoked_review() {
    let mut h = harness("old-grant");
    enable_all(h.state_mut());
    h.run();
    assert!(!h.state().window.is_running());
    assert!(ff_pack(&h).is_none());
    find_maps(&mut h);
    h.state_mut().window.manager.grants.revoke("ff-runs");
    h.step();
    h.step();
    assert!(!h.state().window.is_running());
    assert!(h.query_by_label("Sync map packs").is_none());
    assert!(h.state().grid.changes.is_empty());
    assert!(ff_pack(&h).is_none());
}

#[test]
fn command_identity_and_grants_are_rechecked_when_dispatching_a_scan() {
    let mut h = harness("detector-grants");
    let ctx = h.ctx.clone();
    let s = h.state_mut();
    s.window.grant_everything();
    let manager = &mut s.window.manager;
    let key = manager.scan_commands().remove(0).command.unwrap();
    let ordinary = CommandKey::new(manager.found.iter().find(|f| f.id() == "map-percent").unwrap(), "add");
    let stale = CommandKey { hash: "different".into(), ..key.clone() };
    assert!(manager.scan_command_valid(&key));
    let refused = |manager: &PluginManager, key: &CommandKey| {
        assert!(!manager.scan_command_valid(key));
        assert!(manager.launch_detector_command(&ctx, key, &s.grid, &s.project).is_err());
    };
    refused(manager, &ordinary);
    refused(manager, &stale);
    manager.grants.grants.get_mut("ff-runs").unwrap().capabilities.remove(&Capability::MapsPropose);
    refused(manager, &key);
    assert!(!manager.has_scan_command());
    manager.grants.revoke("ff-runs");
    refused(manager, &key);
    assert!(manager.scan_commands().is_empty());
    assert!(s.grid.changes.is_empty());
}

#[test]
fn an_enabled_network_plugin_can_contribute_multiple_detectors_only_while_ready() {
    let mut h = harness_with("plugin-scan-settings", &["ff-runs"], |_| {});
    let s = h.state_mut();
    let path = s.dir.join("plugins/ff-runs/plugin.toml");
    // Only exercise discovery. The fixture has no network imports.
    let mut text =
        std::fs::read_to_string(&path).unwrap().replace("capabilities = [", "hosts = [\"maps.example.com\"]\ncapabilities = [\"net\", ");
    text.push_str(
        r#"
[[commands]]
id = "second"
title = "More maps"
kind = "detector"
pack = "Extra"

[[settings]]
id = "profile"
label = "Profile"
required = true
"#,
    );
    std::fs::write(path, text).unwrap();
    s.window.rescan();
    s.window.finish_checks();
    s.window.grant_everything();
    let manager = &s.window.manager;
    assert!(!manager.has_scan_command());
    let manifest = manager.found[0].manifest.as_ref().unwrap();
    manager.env.set_setting(manifest, "profile", "example").unwrap();
    let choices = manager.scan_commands();
    assert_eq!(choices.len(), 2);
    assert!(choices.iter().all(|c| c.online));
    assert_ne!(choices[0].id, choices[1].id);
    assert_eq!(choices[1].pack, "Extra");
    let key = choices[1].command.as_ref().unwrap();
    assert!(manager.scan_command_valid(key));
    manager.env.set_setting(manifest, "profile", "").unwrap();
    assert!(!manager.scan_command_valid(key));
    assert!(manager.scan_commands().is_empty());
}

#[test]
fn a_wasm_command_cannot_import_maps_by_omitting_the_detector_declaration() {
    let mut h = harness("disguised-detector");
    let manifest = h.state().dir.join("plugins/ff-runs/plugin.toml");
    let text = std::fs::read_to_string(&manifest).unwrap().replace("kind = \"detector\"", "kind = \"command\"");
    std::fs::write(manifest, text).unwrap();
    h.state_mut().window.rescan();
    h.state_mut().window.finish_checks();
    h.run();
    grant_ff_runs(&mut h);
    let s = h.state_mut();
    assert!(!s.window.manager.has_scan_command());
    s.window.start(&egui::Context::default(), &s.grid, Some(&s.project));
    wait(&mut h);
    let s = h.state();
    assert!(
        s.window.document.note.as_ref().is_some_and(|(_, text)| text.contains("cannot import map definitions")),
        "{:?}",
        s.window.document.note
    );
    assert!(s.window.document.preview.is_none());
    assert_eq!(s.project.pack_list().count(), 1);
    assert!(s.grid.changes.is_empty());
}
