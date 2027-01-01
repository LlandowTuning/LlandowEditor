use super::*;
use le_core::{
    DataMode,
    edit::History,
    maps::{AxisSource, BitField, DetectionEvidence},
    project::{Project, VersionProps},
};

fn entry(at: u64) -> Entry {
    let map = MapDef::new("Bench", "flash", at, 3, 1, DataMode::U8);
    Entry { pack: "p".into(), pack_name: "test".into(), origin: Origin::User, map }
}
fn workspace<'a>(image: &'a Image, maps: &'a [Entry]) -> Workspace<'a> {
    Workspace { history: None, project: "test", version: "v1", element: "flash", image, maps, writable: true, selection: None }
}
fn reply(session: &mut Session, ws: &Workspace<'_>, name: &str, params: Value) -> Value {
    let Outcome::Reply(r) = session.call(ws, name, &params).unwrap() else { panic!("unexpected commit") };
    r
}
fn plan(session: &mut Session, ws: &Workspace<'_>, steps: Value) -> Value {
    reply(session, ws, "preview", json!({"context":fingerprint(ws),"map":"m1","steps":steps}))
}

#[test]
fn compose_before_diffing_page_and_apply_exactly_once() {
    let mut image = Image::new(vec![0; 3]);
    let maps = [entry(0)];
    let ws = workspace(&image, &maps);
    let mut session = Session::default();
    let p = plan(&mut session, &ws, json!([{"op":"set","cell":[0,2],"value":10}]));
    let first = &p["token"];
    assert!(session.approve(first.as_str().unwrap()));
    let p = reply(
        &mut session,
        &ws,
        "changeset",
        json!({"action":"append","token":first,
        "steps":[{"op":"blend","along":"x","spacing":"index","columns":[0,2]}]}),
    );
    assert_eq!(p["changedCells"], 2);
    assert_eq!(p["approved"], false);
    assert_ne!(p["token"], *first);
    assert!(session.call(&ws, "apply", &json!({"token":first})).is_err());
    let token = &p["token"];
    let page = reply(&mut session, &ws, "changeset", json!({"token":token,"limit":1}));
    assert_eq!(page["nextOffset"], 1);
    assert_eq!(page["changes"][0]["after"], 5.);
    let page = reply(&mut session, &ws, "changeset", json!({"token":token,"offset":1}));
    assert_eq!(page["changes"][0]["after"], 10.);
    assert_eq!(image.data(), [0; 3]);
    let apply = json!({"token":token});
    assert!(session.call(&ws, "apply", &apply).is_err());
    assert!(session.approve(token.as_str().unwrap()));
    let Outcome::Commit { proposal, mut receipt } = session.call(&ws, "apply", &apply).unwrap() else { panic!() };
    let mut history = History::default();
    history.apply(&mut image, proposal);
    assert_eq!(image.data(), [0, 5, 10]);
    assert_eq!(receipt["sha256"], hash(image.data()));
    session.committed(&workspace(&image, &maps), &mut receipt);
    assert_eq!(receipt["revision"], image.revision());
    let after = workspace(&image, &maps);
    assert!(session.call(&after, "context", &json!({"context":p["context"]})).is_err());
    let fresh = reply(&mut session, &after, "context", json!({"context":receipt["context"]}));
    assert_eq!(fresh["context"], receipt["context"]);
    assert_eq!(reply(&mut session, &workspace(&image, &maps), "apply", apply)["replayed"], true);
    history.undo(&mut image);
    assert_eq!(image.data(), [0; 3]);
    assert!(!history.can_undo());
}

#[test]
fn changing_the_interpretation_selection_or_access_invalidates_approval() {
    let image = Image::new(vec![10; 3]);
    let maps = [entry(0)];
    for kind in 0..5 {
        let mut s = Session::default();
        let mut changed = maps.clone();
        let p = plan(&mut s, &workspace(&image, &maps), json!([{"op":"add","cell":[0,0],"value":1}]));
        let token = &p["token"];
        assert!(s.approve(token.as_str().unwrap()));
        let mut ws = workspace(&image, &maps);
        match kind {
            0 => {
                changed[0].map.factor = 0.1;
                ws.maps = &changed;
            }
            1 => ws.writable = false,
            2 => ws.selection = Some(json!({"row":1})),
            3 => ws.version = "v2",
            _ => {
                changed[0].map.mirror_x = true;
                ws.maps = &changed;
            }
        }
        assert!(s.call(&ws, "apply", &json!({"token":token})).is_err());
        assert!(s.review().is_none());
    }
}

#[test]
fn never_silently_expand_an_agent_selection_or_skip_a_bad_map() {
    let image = Image::new(vec![10; 6]);
    let mut s = Session::default();
    let mut maps = [entry(0), entry(3)];
    for kind in 0..4 {
        maps[1] = entry(3);
        match kind {
            0 => maps[1].map.read_only = true,
            1 => maps[1].map.potential = true,
            2 => maps[1].map.evidence = Some(DetectionEvidence { conflict: true, ..Default::default() }),
            _ => maps[1].map.address = 1,
        }
        let ws = workspace(&image, &maps);
        let bad = json!({"map":"m1","context":fingerprint(&ws),"steps":[
            {"op":"add","cell":[0,1],"value":1},{"map":"m2","op":"add","cell":[0,0],"value":2}]});
        assert!(s.call(&ws, "preview", &bad).is_err());
        assert!(s.review().is_none());
    }
    let ws = workspace(&image, &maps);
    let bad = json!({"map":"m1","context":fingerprint(&ws),"steps":[{"op":"add","cell":[0,1],"value":1}]});
    assert!(s.call(&ws, "preview", &bad).unwrap_err().contains("m2"));
    assert_eq!(image.data(), [10; 6]);
}

#[test]
fn only_named_bits_change_and_disabled_writes_stay_disabled() {
    let image = Image::new(vec![0xA0; 3]);
    let mut s = Session::default();
    let mut maps = [entry(0), entry(0)];
    for (i, entry) in maps.iter_mut().enumerate() {
        entry.map.bits = Some(BitField { offset: (i * 4) as u8, width: 4 })
    }
    let mut ws = workspace(&image, &maps);
    let p = plan(&mut s, &ws, json!([{"op":"set","cell":[0,1],"value":5}]));
    assert_eq!(p["changedBytes"], 1);
    assert_eq!(p["sha256"], hash(&[0xA0, 0xA5, 0xA0]));
    ws.writable = false;
    assert!(s.call(&ws, "preview", &json!({"context":fingerprint(&ws),"steps":[]})).is_err());
}

#[test]
fn copy_a_compatible_bank_then_remove_step_and_discard() {
    let data = Image::new(vec![4, 5, 6, 0, 0, 0]);
    let maps = [entry(0), entry(3)];
    let ws = workspace(&data, &maps);
    let mut s = Session::default();
    let p = plan(&mut s, &ws, json!([{"op":"add","cell":[0,1],"value":5},{"op":"copy","map":"m2","from":"m1"}]));
    assert_eq!(p["sha256"], hash(&[4, 10, 6, 4, 10, 6]));
    let p = reply(&mut s, &ws, "changeset", json!({"token":p["token"],"action":"remove","index":0}));
    assert_eq!(p["sha256"], hash(&[4, 5, 6, 4, 5, 6]));
    reply(&mut s, &ws, "changeset", json!({"token":p["token"],"action":"discard"}));
    assert!(s.review().is_none());
}

#[test]
fn resample_is_separate_and_cannot_rewrite_a_neighbours_breakpoints() {
    let data = Image::new(vec![0, 2, 4, 0, 2, 4, 1, 2, 3]);
    let mut maps = [entry(0), entry(3)];
    for entry in &mut maps {
        entry.map.x_axis.source =
            AxisSource::Memory { address: 6, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
    }
    let ws = workspace(&data, &maps);
    let mut s = Session::default();
    let mut p = json!({"map":"m1","context":fingerprint(&ws),"steps":[{"op":"resample","xValues":[1,3,5]}]});
    assert!(s.call(&ws, "preview", &p).unwrap_err().contains("changeAxes"));
    p["require"] = json!({"changeAxes":true});
    assert!(s.call(&ws, "preview", &p).unwrap_err().contains("m2"));
    let single = workspace(&data, &maps[..1]);
    p["context"] = json!(fingerprint(&single));
    let approved = reply(&mut s, &single, "preview", p);
    assert_eq!(approved["maps"][0]["changedBreakpoints"], 2);
}

#[test]
fn read_and_transfer_one_saved_version_without_sending_an_array() {
    let dir = tempfile::tempdir().unwrap();
    let image = Image::new(vec![0; 256]);
    let mut project = Project::create(&dir.path().join("lab.ltproj"), "lab", image.data().to_vec()).unwrap();
    let base = project.root_version_id().to_owned();
    let mut donor = image.data().to_vec();
    donor[..3].copy_from_slice(&[30, 40, 50]);
    let saved = project.import_version(&base, 0, donor, VersionProps::named("donor")).unwrap();
    let mut maps = [entry(0)];
    maps[0].map.element_id = project.manifest().elements[0].element_id.clone();
    let ws = Workspace { history: Some(&project), version: &base, element: &maps[0].map.element_id, ..workspace(&image, &maps) };
    let mut s = Session::default();
    let c = reply(&mut s, &ws, "context", json!({}));
    assert_eq!(c["versions"][0]["id"], saved);
    let v = reply(&mut s, &ws, "view", json!({"map":"m1","version":saved,"context":c["context"],"detail":"changed"}));
    assert_eq!(v["cells"][1]["current"], 40.);
    let p = plan(&mut s, &ws, json!([{"op":"copyVersion","version":saved,"columns":[0,1]}]));
    assert_eq!(p["changedCells"], 2);
    assert_eq!(p["changes"][1]["after"], 40.);
    assert_eq!(project.working(0), Some(image.data()));
}
