use super::*;
use crate::services::hosted_import::{Output, Reply, Source};
use le_core::provenance::{Conversion, ProviderRecord};
use std::path::Path;

const FILE: &str = "sample.ols";
const ARCHIVE: &[u8] = b"selected archive";

fn provider() -> ProviderRecord {
    ProviderRecord {
        id: "test".into(),
        name: "Project converter".into(),
        version: "1".into(),
        source: le_core::provenance::EXTENSION.into(),
        plugin_hash: None,
        contract: 1,
    }
}

fn fixture(s: &mut State) -> Pack {
    let project = &mut s.project;
    let provider = provider();
    let original = project.versions().original_version_id.clone();
    let conversion = Conversion { provider: provider.clone(), element: "Original".into(), notes: vec![] };
    project.keep_converted_bytes(&original, Path::new(FILE), conversion, ARCHIVE).unwrap();
    let mut pack = Pack::new("WinOLS OLS", Origin::Imported);
    pack.maps.push(MapDef::new("Torque", &element_of(project), 16, 4, 1, DataMode::U8));
    le_core::ltdef::record_source(&mut pack, "WinOLS OLS", FILE, &[], &[]);
    pack.source.as_mut().unwrap().converter = Some(provider);
    project.save_pack(pack.clone()).unwrap();
    std::fs::write(s.dir.join(FILE), ARCHIVE).unwrap();
    s.maps.hosted = Some(le_services::testing::FakeServices::new().shared().1);
    pack
}

fn reply(s: &State, pack: &Pack, wrong: bool) -> Reply {
    let source = Source::new(&s.project, &s.dir.join(FILE), 0).unwrap();
    let mut target = le_core::ltdef::target_of(s.project.manifest(), &element_of(&s.project), None).unwrap();
    if wrong {
        target.sha256 = "a".repeat(64);
    }
    let mut updated = pack.clone();
    updated.maps[0].factor = 0.5;
    let bytes = le_core::ltdef::write(&updated, None, target, None).into_bytes();
    Reply { source, output: Output::Project { bytes, provider: provider(), notes: vec![] } }
}

#[test]
fn refresh_adopts_only_the_imported_pack_and_preserves_undo_and_personal_copies() {
    let mut h = harness();
    let s = h.state_mut();
    let pack = fixture(s);
    let mut local = Pack::new(DEFAULT_PACK_NAME, Origin::User);
    let mut copy = pack.maps[0].clone();
    copy.map_id = maps::new_id();
    copy.factor = 0.125;
    local.maps.push(copy);
    s.project.save_pack(local.clone()).unwrap();
    let result = reply(s, &pack, false);
    s.maps.review_result(&s.project, result);
    assert_eq!(s.maps.importing.as_ref().unwrap().update.as_ref(), Some(&pack.pack_id));
    h.run();
    h.run();
    if !h.state().maps.importing.as_ref().unwrap().reviewed {
        h.get_by_label("I reviewed the placement and conversion report").click();
        h.run();
    }
    h.get_by_label("Update pack").click();
    h.run();
    let s = h.state_mut();
    settle(s);
    let revised = s.project.pack(&pack.pack_id).unwrap().clone();
    assert_eq!(revised.maps[0].factor, 0.5);
    assert!(revised.is_source() && revised.owner.is_some());
    assert_eq!(s.project.attachments().unwrap().len(), 1);
    assert_eq!(s.project.pack(&local.pack_id), Some(&local));
    s.grid.undo();
    settle(s);
    assert_eq!(s.project.pack(&pack.pack_id), Some(&pack));
    s.grid.redo();
    settle(s);
    assert_eq!(s.project.pack(&pack.pack_id), Some(&revised));
    let result = reply(s, &pack, false);
    s.maps.review_result(&s.project, result);
    assert_eq!(s.maps.importing.as_ref().unwrap().update.as_ref(), Some(&pack.pack_id));
    let reopened = Project::open_read_only(s.project.root()).unwrap();
    assert_eq!(reopened.pack_list().count(), 2);
    assert_eq!(reopened.pack(&local.pack_id), Some(&local));
    assert_eq!(reopened.pack(&pack.pack_id), Some(&revised));
}

#[test]
fn the_first_refresh_of_a_winols_project_matches_a_pack_even_when_all_maps_are_hidden() {
    let mut h = harness();
    let s = h.state_mut();
    let pack = fixture(s);
    s.maps.set_source_hidden(&mut s.project, &pack.pack_id, std::slice::from_ref(&pack.maps[0].map_id), true);
    s.maps.review_result(&s.project, reply(s, &pack, false));
    assert_eq!(s.maps.importing.as_ref().unwrap().update.as_ref(), Some(&pack.pack_id));
    h.run();
    h.run();
    if !h.state().maps.importing.as_ref().unwrap().reviewed {
        h.get_by_label("I reviewed the placement and conversion report").click();
        h.run();
    }
    h.get_by_label("Update pack").click();
    h.run();
    let project = &h.state().project;
    assert_eq!(project.pack_list().count(), 1);
    let updated = project.pack(&pack.pack_id).unwrap();
    assert!(updated.maps.is_empty());
    assert_eq!(updated.dismissed[0].map.factor, 0.5);
}

#[test]
fn wrong_target_changed_archive_and_ambiguous_snapshots_never_update_maps() {
    let mut h = harness();
    let s = h.state_mut();
    let pack = fixture(s);
    let generation = s.project.pack_generation();
    let wrong = reply(s, &pack, true);
    s.maps.review_result(&s.project, wrong);
    assert!(s.maps.importing.is_none() && s.maps.problem.is_some());
    std::fs::write(s.dir.join(FILE), b"other archive").unwrap();
    let changed = reply(s, &pack, false);
    s.maps.review_result(&s.project, changed);
    assert!(s.maps.importing.is_none() && s.maps.problem.as_deref().unwrap().contains("unique original"));
    assert_eq!(generation, s.project.pack_generation());
    std::fs::write(s.dir.join(FILE), ARCHIVE).unwrap();
    let mut second = pack.clone();
    second.pack_id = maps::new_id();
    second.maps[0].map_id = maps::new_id();
    s.project.save_pack(second.clone()).unwrap();
    let generation = s.project.pack_generation();
    let ambiguous = reply(s, &pack, false);
    s.maps.review_result(&s.project, ambiguous);
    assert!(s.maps.importing.is_none() && s.maps.problem.as_deref().unwrap().contains("unique original"));
    assert_eq!(generation, s.project.pack_generation());
    assert_eq!(s.project.pack(&pack.pack_id), Some(&pack));
    assert_eq!(s.project.pack(&second.pack_id), Some(&second));
}

#[test]
fn ols_requires_project_converter_and_never_uploads_on_selection_or_cancel() {
    let mut h = harness();
    let s = h.state_mut();
    let pack = fixture(s);
    let (fake, online) = le_services::testing::FakeServices::new().shared();
    s.maps.hosted = Some(online);
    let path = s.dir.join(FILE);
    s.maps.import_file(&path, Some(&s.project), false);
    assert!(s.maps.problem.is_some() && !s.maps.definition_job.busy());
    s.maps.import_file(&path, Some(&s.project), true);
    h.run();
    assert!(h.query_by_label("I have the right to use this WinOLS file").is_none());
    h.get_by_label("Convert");
    h.get_by_label("Cancel").click();
    h.run();
    assert!(!h.state().maps.definition_job.busy());
    assert_eq!(h.state().project.pack(&pack.pack_id), Some(&pack));
    assert_eq!(fake.count(""), 0);
}
