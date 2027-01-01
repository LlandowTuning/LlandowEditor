use super::*;
use crate::services::extensions::tests::TempDir;
use le_core::index::Index;
use le_core::maps::MapDef;

fn stock() -> Vec<u8> {
    (0..4096u32).map(|i| (i * 7 + i / 64) as u8).collect()
}

fn changed(changes: usize) -> Vec<u8> {
    let mut image = stock();
    for i in 0..changes {
        image[i * 37 % 4096] ^= 0xA5;
    }
    image
}

/// A project in the library with this Original and this many maps.
fn project(root: &Path, name: &str, original: Vec<u8>, maps: usize) -> PathBuf {
    let path = root.join(format!("{name}.ltproj"));
    let mut p = Project::create(&path, name, original).unwrap();
    if maps > 0 {
        let element = p.manifest().elements[0].element_id.clone();
        let mut pack = Pack::new("Known", Origin::User);
        pack.maps.extend((0..maps).map(|i| MapDef::new(&format!("Map {i}"), &element, 64 * i as u64, 4, 2, le_core::DataMode::U8)));
        p.save_pack(pack).unwrap();
    }
    path
}

/// The fingerprints of the library as the browser's pass would save them.
fn fingerprint(root: &Path, cache: &Path) {
    let mut index = Index::empty(root);
    index.refresh(root);
    let mut prints = Fingerprints::empty(root);
    for entry in &index.entries {
        prints.put(fingerprints::read_project(root, entry, None).record);
    }
    prints.save(cache).unwrap();
}

#[test]
fn close_projects_with_maps_are_offered_closest_first_and_no_others() {
    let dir = TempDir::new("similar-look");
    let root = dir.0.join("projects");
    let cache = dir.0.join("cache").join("0123.fingerprints.json");
    let own = project(&root, "Own", stock(), 0);
    project(&root, "Tuned a lot", changed(40), 3);
    project(&root, "Same", stock(), 2);
    project(&root, "Tuned a little", changed(10), 1);
    project(&root, "Same without maps", stock(), 0);
    project(&root, "Another software", vec![9; 4096], 5);
    let mut longer = stock();
    longer.extend(stock());
    project(&root, "Another length", longer, 5);

    // Without fingerprints nothing is known, and nothing is offered.
    assert_eq!(look(&root, &cache, &own, &stock()), Found::default());

    fingerprint(&root, &cache);
    let found = look(&root, &cache, &own, &stock());
    assert!(found.ready);
    let rows: Vec<(&str, bool, usize)> = found.candidates.iter().map(|c| (c.name.as_str(), c.same, c.maps)).collect();
    assert_eq!(rows, [("Same", true, 2), ("Tuned a little", false, 1), ("Tuned a lot", false, 3)]);
    assert_eq!(found.candidates[1].equal, 4086. / 4096.);
    assert_eq!(closeness(&found.candidates[1]), "99.7% equal");
    assert_eq!(
        offer(&found.candidates).unwrap(),
        "3 projects in your library are close to this file. The closest has the same file and 2 maps."
    );
    assert_eq!(
        offer(&found.candidates[1..2]).unwrap(),
        "1 project in your library is close to this file. It is 99.7% equal and has 1 map."
    );
    assert_eq!(offer(&[]), None);

    // A project is never offered its own maps.
    let same = root.join("Same.ltproj");
    assert!(look(&root, &cache, &same, &stock()).candidates.iter().all(|c| c.path != same));
}

#[test]
fn choosing_a_project_starts_the_import_review_and_adds_no_map_before_it() {
    let dir = TempDir::new("similar-take");
    let root = dir.0.join("projects");
    let own = project(&root, "Own", stock(), 0);
    let same = project(&root, "Same", stock(), 2);
    let near = project(&root, "Near", changed(10), 3);
    let far = project(&root, "Far", vec![9; 4096], 3);
    let before = std::fs::read(same.join("project.json")).unwrap();

    let ctx = egui::Context::default();
    let mut app = crate::tests::app(&ctx);
    assert!(app.load_project(crate::ProjectTarget::Open(own)));

    // A project that is no longer close is refused, and so is one that is gone.
    assert!(hold(&far, &stock()).is_err());
    assert!(hold(&root.join("Gone.ltproj"), &stock()).is_err());
    app.take_held_maps(hold(&far, &stock()));
    assert!(app.tools.similar.problem.is_some() && app.maps.reviewing().is_none());

    // The same file: the review knows it is the same file and asks for no tick.
    app.take_held_maps(hold(&same, &stock()));
    assert_eq!(app.maps.reviewing(), Some((2, true)));
    assert_eq!(app.project.as_ref().unwrap().pack_list().count(), 0, "nothing is added before the review is accepted");
    assert_eq!(std::fs::read(same.join("project.json")).unwrap(), before, "the other project is only read");

    // A second one waits until the first review is over.
    app.take_held_maps(hold(&near, &stock()));
    assert_eq!(app.tools.similar.problem.as_deref(), Some("Finish the current review first."));
    assert_eq!(app.maps.reviewing(), Some((2, true)));
}

#[test]
fn a_file_that_is_only_close_is_reviewed_as_one_that_fits_by_length() {
    let dir = TempDir::new("similar-near");
    let root = dir.0.join("projects");
    let own = project(&root, "Own", stock(), 0);
    let near = project(&root, "Near", changed(10), 3);
    let ctx = egui::Context::default();
    let mut app = crate::tests::app(&ctx);
    assert!(app.load_project(crate::ProjectTarget::Open(own)));
    app.take_held_maps(hold(&near, &stock()));
    // Not the same file: the user has to tick that the placement was reviewed.
    assert_eq!(app.maps.reviewing(), Some((3, false)));
    assert_eq!(app.project.as_ref().unwrap().pack_list().count(), 0);
}

#[test]
fn the_offer_after_a_new_project_is_on_unless_switched_off_and_is_kept() {
    use crate::app::settings::Settings;
    assert!(
        serde_json::from_str::<Settings>(r#"{"descending":true}"#).unwrap().offer_similar_maps,
        "on for settings saved before the switch"
    );
    let text = serde_json::to_string(&Settings { offer_similar_maps: false, ..Default::default() }).unwrap();
    assert!(text.contains("\"offerSimilarMaps\":false"), "{text}");
    assert!(!serde_json::from_str::<Settings>(&text).unwrap().offer_similar_maps);
}

#[test]
fn the_banner_opens_the_window_and_not_now_puts_it_away() {
    use egui_kittest::{Harness, kittest::Queryable};
    let dir = TempDir::new("similar-banner");
    let own = project(&dir.0, "Own", stock(), 0);
    let ctx = egui::Context::default();
    let mut app = crate::tests::app(&ctx);
    assert!(app.load_project(crate::ProjectTarget::Open(own.clone())));
    let candidate =
        Candidate {
            path: dir.0.join("Golf.ltproj"), name: "Golf".into(), about: "VW · Golf".into(), same: false, equal: 0.992, maps: 412
        };
    let offered = || SimilarMaps {
        project: Some(own.clone()),
        found: Some(Found { ready: true, candidates: vec![candidate.clone()] }),
        offering: true,
        ..Default::default()
    };
    app.tools.similar = offered();
    let mut h = Harness::builder()
        .with_size([1100., 700.])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, app: &mut EditorWindow| app.similar_maps(ui), app);
    h.run_steps(4);
    h.get_by_label("1 project in your library is close to this file. It is 99.2% equal and has 412 maps.");
    h.get_by_label("Not now").click();
    h.run_steps(4);
    assert!(h.query_by_label("Not now").is_none() && !h.state().tools.similar.open);

    h.state_mut().tools.similar = offered();
    h.run_steps(4);
    h.get_by_label("Show…").click();
    h.run_steps(4);
    assert!(h.state().tools.similar.open && h.query_by_label("Not now").is_none());
    h.get_by_label("99.2% equal");
    h.get_by_label("Import maps…");
}
