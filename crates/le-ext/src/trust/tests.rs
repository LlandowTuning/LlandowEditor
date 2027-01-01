use super::*;

fn temp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("le-grants-{}-{}", std::process::id(), le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn granted() -> Grants {
    let mut g = Grants::default();
    g.grants.insert(
        "p".into(),
        Grant {
            hash: "abc".into(),
            capabilities: BTreeSet::from([Capability::ImageRead]),
            version: "1".into(),
            offer_maps: BTreeSet::new(),
        },
    );
    g
}

fn detector() -> Manifest {
    Manifest::parse(
        r#"
id = "demo"
name = "Demo"
version = "1"
interface = 1
wasm = "demo.wasm"
capabilities = ["image.read", "maps.propose", "log"]

[[commands]]
id = "first"
title = "First"
kind = "detector"

[[commands]]
id = "second"
title = "Second"
kind = "detector"

[[commands]]
id = "manual"
title = "Manual"
"#,
    )
    .unwrap()
}

#[test]
fn detector_consent_is_per_command_and_off_for_existing_grants() {
    let m = detector();
    let dir = temp();
    let path = dir.join("plugin-grants.json");
    std::fs::write(&path, br#"{"grants":{"demo":{"hash":"a","version":"1","capabilities":["image.read","maps.propose","log"]}}}"#).unwrap();
    let mut g = Grants::load(&path);
    assert_eq!(g.status(&m.id, "a"), Status::Granted(m.requested()));
    assert!(!g.offers_maps(&m, "a", "first"));
    g.set_offers_maps(&m, "a", "first", true).unwrap();
    g.grant(&m, "a", &m.requested());
    g.save(&path).unwrap();
    let mut g = Grants::load(&path);
    assert!(g.offers_maps(&m, "a", "first"));
    assert!(!g.offers_maps(&m, "a", "second"));
    g.set_offers_maps(&m, "a", "second", true).unwrap();
    g.set_offers_maps(&m, "a", "first", false).unwrap();
    assert!(!g.offers_maps(&m, "a", "first"));
    assert!(g.offers_maps(&m, "a", "second"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn regrant_after_replacement_revocation_or_permission_loss_needs_fresh_consent() {
    let m = detector();
    let mut g = Grants::default();
    assert!(g.set_offers_maps(&m, "a", "first", true).is_err());
    g.grant(&m, "a", &m.requested());
    g.set_offers_maps(&m, "a", "first", true).unwrap();
    assert!(!g.offers_maps(&m, "b", "first"));
    assert!(g.set_offers_maps(&m, "b", "first", true).is_err());
    g.grant(&m, "b", &m.requested());
    assert!(!g.offers_maps(&m, "b", "first"));
    g.set_offers_maps(&m, "b", "first", true).unwrap();
    g.grant(&m, "b", &BTreeSet::from([Capability::ImageRead, Capability::MapsPropose]));
    assert!(!g.offers_maps(&m, "b", "first"));
    assert!(g.set_offers_maps(&m, "b", "first", true).is_err(), "even log must be granted if requested");
    g.grant(&m, "b", &m.requested());
    assert!(!g.offers_maps(&m, "b", "first"));
    g.set_offers_maps(&m, "b", "first", true).unwrap();
    g.revoke(&m.id);
    g.grant(&m, "b", &m.requested());
    assert!(!g.offers_maps(&m, "b", "first"));
}

#[test]
fn only_local_read_and_propose_detectors_qualify_even_with_a_saved_preference() {
    let mut m = detector();
    m.capabilities.retain(|c| c != "log");
    assert!(eligible_detector(&m, "first"));
    let mut g = Grants::default();
    g.grant(&m, "a", &m.requested());
    g.set_offers_maps(&m, "a", "first", true).unwrap();
    for id in ["manual", "missing"] {
        assert!(!eligible_detector(&m, id));
        assert!(g.set_offers_maps(&m, "a", id, true).is_err());
    }
    for cap in Capability::ALL {
        if cap == Capability::Log {
            continue;
        }
        let mut other = m.clone();
        if m.requested().contains(&cap) {
            other.capabilities.retain(|c| c != cap.key());
        } else {
            other.capabilities.push(cap.key().into());
        }
        assert!(!eligible_detector(&other, "first"), "{cap}");
        assert!(!g.offers_maps(&other, "a", "first"), "{cap}");
    }
    m.commands[0].kind = Kind::Command;
    assert!(!g.offers_maps(&m, "a", "first"));
    m.commands.remove(0);
    assert!(!g.offers_maps(&m, "a", "first"));
}

#[test]
fn a_loaded_preference_cannot_bypass_manifest_and_grant_checks() {
    let dir = temp();
    let path = dir.join("plugin-grants.json");
    let m = detector();
    let mut g = Grants::default();
    g.grant(&m, "a", &m.requested());
    g.grants.get_mut("demo").unwrap().offer_maps = ["first", "manual", "unknown", "not an id"].map(String::from).into();
    g.save(&path).unwrap();
    let mut g = Grants::load(&path);
    assert!(!g.grants["demo"].offer_maps.contains("not an id"));
    assert!(g.offers_maps(&m, "a", "first"));
    assert!(!g.offers_maps(&m, "a", "manual"));
    assert!(!g.offers_maps(&m, "a", "unknown"));
    g.grants.get_mut("demo").unwrap().capabilities.remove(&Capability::ImageRead);
    g.save(&path).unwrap();
    assert!(Grants::load(&path).grants["demo"].offer_maps.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_saved_file_carries_its_version_and_reads_back() {
    let dir = temp();
    let file = dir.join("plugin-grants.json");
    granted().save(&file).unwrap();
    let text: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(text["schemaVersion"], GRANTS_VERSION);
    assert_eq!(Grants::load(&file), granted());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_with_no_version_is_read_and_stamped_on_the_next_save() {
    let dir = temp();
    let file = dir.join("plugin-grants.json");
    std::fs::write(&file, serde_json::to_vec(&granted()).unwrap()).unwrap();
    let g = Grants::load(&file);
    assert_eq!(g, granted(), "an unversioned file is read as version 1");
    g.save(&file).unwrap();
    let text: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(text["schemaVersion"], GRANTS_VERSION);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no backup for a file that was not newer");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_newer_file_grants_nothing_and_is_copied_aside_once_before_it_is_overwritten() {
    let dir = temp();
    let file = dir.join("plugin-grants.json");
    let newer = br#"{"schemaVersion": 9, "grants": {"p": {"hash": "abc", "capabilities": ["image.read"]}}}"#;
    std::fs::write(&file, newer).unwrap();
    assert_eq!(Grants::load(&file), Grants::default(), "fails safe: nothing is granted");
    assert_eq!(std::fs::read(&file).unwrap(), newer, "loading changes nothing");
    // The first save keeps what was there.
    Grants::default().save(&file).unwrap();
    let copy = dir.join("plugin-grants.json.newer-9.bak");
    assert_eq!(std::fs::read(&copy).unwrap(), newer);
    let now: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(now["schemaVersion"], GRANTS_VERSION);
    // Later saves do not touch the copy.
    granted().save(&file).unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), newer);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unreadable_file_grants_nothing() {
    let dir = temp();
    let file = dir.join("plugin-grants.json");
    for junk in ["", "not json", "[1]", r#"{"grants": 5}"#] {
        std::fs::write(&file, junk).unwrap();
        assert_eq!(Grants::load(&file), Grants::default(), "{junk:?}");
    }
    assert_eq!(Grants::load(&dir.join("missing.json")), Grants::default());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_with_a_field_of_the_wrong_kind_is_kept_before_it_is_overwritten() {
    let dir = temp();
    let file = dir.join("plugin-grants.json");
    let wrong = br#"{"schemaVersion":1,"grants":5}"#;
    std::fs::write(&file, wrong).unwrap();
    let grants = Grants::load(&file);
    assert!(grants.grants.is_empty());
    grants.save(&file).unwrap();
    assert_eq!(std::fs::read(le_core::userfile::unreadable_path(&file, wrong)).unwrap(), wrong);
    let _ = std::fs::remove_dir_all(&dir);
}
