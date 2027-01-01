use super::*;
use crate::services::extensions::tests::TempDir;
use le_core::{DataMode, maps::Origin};

fn candidate(at: u64, factor: f64) -> MapDef {
    let mut map = MapDef::new("Torque", "flash", at, 2, 2, DataMode::U8);
    map.factor = factor;
    map.potential = true;
    map
}

fn change(provider: &str, pack_name: &str, group: Option<MapGroup>, maps: Vec<MapDef>) -> PackChange {
    let mut pack = Pack::new(pack_name, Origin::Scan);
    pack.owner = Some(format!("{provider}:{}", group.map_or("scan", MapGroup::owner)));
    pack.maps = maps;
    PackChange { pack_id: pack.pack_id.clone(), after: Some(pack), before: None }
}

fn prepare(changes: &[PackChange]) -> Review {
    let dir = TempDir::new("review-scan");
    let mut project = Project::create(&dir.0.join("Test.ltproj"), "Test", vec![0; 64]).unwrap();
    let mut input = changes.to_vec();
    for c in &mut input {
        for m in &mut c.after.as_mut().unwrap().maps {
            m.element_id = project.active_element().element_id.clone();
        }
    }
    let mut review = Review::default();
    review.prepare(&input, &mut project, &[0; 64], None);
    review
}

#[test]
fn same_address_alternatives_are_visible_in_every_complete_snapshot() {
    let mut changes = vec![
        change("shapes", "Shapes", None, vec![candidate(8, 1.), candidate(8, 2.)]),
        change("ecu", "Confirmed", Some(MapGroup::Confirmed), vec![candidate(8, 3.)]),
        change("ecu", "Potential", Some(MapGroup::Potential), vec![candidate(8, 4.)]),
    ];
    let review = prepare(&changes);
    assert_eq!(review.packs.len(), 3);
    assert_eq!(review.packs.iter().flat_map(|p| &p.proposals).count(), 4);
    assert_eq!(review.packs[2].proposals.len(), 2);
    let pack = changes.pop().unwrap().after.unwrap();
    assert_eq!(pack.maps[0].factor, 4.);
}

#[test]
fn replacement_preview_includes_old_offsets_and_empty_packs() {
    let mut c = change("one", "A", None, vec![candidate(8, 1.)]);
    c.before = c.after.clone();
    c.after.as_mut().unwrap().maps[0].factor = 4.;
    assert_eq!(prepare(&[c.clone()]).packs[0].proposals[0].factor, 4.);
    c.after.as_mut().unwrap().maps.clear();
    assert!(prepare(&[c]).packs[0].proposals.is_empty());
}
