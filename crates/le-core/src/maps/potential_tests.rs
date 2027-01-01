use super::*;

fn pack() -> Pack {
    let mut p = Pack::new("Found maps", Origin::Scan);
    for (i, a) in [0x100u64, 0x200, 0x300].iter().enumerate() {
        let mut m = MapDef::new(&format!("KF {i}"), "e1", *a, 4, 2, DataMode::U16LoHi);
        m.potential = i != 2;
        p.maps.push(m);
    }
    p
}

#[test]
fn potential_and_dismissed_are_written_only_when_used() {
    let plain = serde_json::to_value(MapDef::new("M", "e1", 0, 1, 1, DataMode::U8)).unwrap();
    assert!(plain.get("potential").is_none());
    let p = Pack::new("P", Origin::User);
    assert!(serde_json::to_value(&p).unwrap().get("dismissed").is_none());
    // A pack written before these fields reads with neither.
    let mut old = serde_json::to_value(pack()).unwrap();
    for m in old["maps"].as_array_mut().unwrap() {
        m.as_object_mut().unwrap().remove("potential");
    }
    let read: Pack = serde_json::from_value(old).unwrap();
    assert_eq!(read.potential_count(), 0);
    assert!(read.dismissed.is_empty());
}

#[test]
fn confirm_dismiss_and_restore_personal_finds() {
    let mut p = pack();
    p.origin = Origin::User;
    assert_eq!(p.potential_count(), 2);
    let ids = |p: &Pack, i: usize| vec![p.maps[i].map_id.clone()];

    let confirmed = p.confirmed(&ids(&p, 0)).unwrap();
    assert!(!confirmed.maps[0].potential && confirmed.maps[1].potential);
    assert!(p.confirmed(&ids(&p, 2)).is_none(), "already confirmed");

    // Dismissing takes a potential map out and keeps it.
    let both = vec![p.maps[1].map_id.clone(), p.maps[2].map_id.clone()];
    let dismissed = p.with_dismissed(&both).unwrap();
    assert_eq!(dismissed.maps.len(), 2, "the confirmed map is not dismissed");
    assert_eq!(dismissed.dismissed.len(), 1);
    assert_eq!(dismissed.dismissed[0].map, p.maps[1]);
    assert!(dismissed.dismissed_keys().contains(&p.maps[1].find_key()));
    assert!(p.with_dismissed(&ids(&p, 2)).is_none(), "a confirmed map is deleted, not dismissed");

    // Restoring puts it back, still potential, and clears the mask.
    let back = dismissed.with_restored(&ids(&p, 1)).unwrap();
    assert!(back.dismissed.is_empty());
    assert_eq!(back.maps.len(), 3);
    assert!(back.maps.iter().any(|m| m.map_id == p.maps[1].map_id && m.potential));
    assert!(dismissed.with_restored(&["nope".into()]).is_none());

    // The same find already back in the pack is not added twice.
    let mut again = dismissed.clone();
    let mut twin = p.maps[1].clone();
    twin.map_id = new_id();
    again.maps.push(twin);
    assert_eq!(again.with_restored(&ids(&p, 1)).unwrap().maps.len(), 3);
}

#[test]
fn a_hidden_source_row_does_not_hide_its_peers_and_restores_the_latest_revision() {
    for origin in [Origin::Scan, Origin::Imported] {
        let mut source = pack();
        source.origin = origin;
        let original = source.maps[2].clone();
        let mut peer = original.clone();
        peer.map_id = new_id();
        peer.factor = 0.5;
        source.maps.push(peer.clone());
        let ids = std::slice::from_ref(&original.map_id);
        let hidden = source.with_dismissed(ids).unwrap();
        assert_eq!(hidden.dismissed[0].map, original);
        assert_eq!(hidden.map(&peer.map_id), Some(&peer));

        // Only the visible peer returns. The hidden choice must survive.
        let mut missing = source.clone();
        missing.maps.remove(2);
        missing.maps[2].map_id = new_id();
        missing.preserve_hidden(&hidden);
        assert_eq!(missing.dismissed, hidden.dismissed);
        assert_eq!(missing.maps[2].factor, peer.factor);

        // Both return in a different order with new IDs and one revised row.
        let mut refreshed = source.clone();
        refreshed.maps.swap(2, 3);
        for m in &mut refreshed.maps {
            m.map_id = new_id();
        }
        refreshed.maps[3].name = "Updated".into();
        refreshed.maps[3].factor = 0.25;
        refreshed.preserve_hidden(&missing);
        assert_eq!(refreshed.maps.len(), 3);
        assert_eq!(refreshed.maps[2].factor, peer.factor);
        assert_eq!(refreshed.dismissed[0].dismissed_at, hidden.dismissed[0].dismissed_at);
        let restored = refreshed.with_restored(ids).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored.maps.len(), 4);
        assert!(restored.dismissed.is_empty());
        let latest = restored.map(&original.map_id).unwrap();
        assert!(!latest.potential);
        assert_eq!(latest.name, "Updated");
        assert_eq!(latest.factor, 0.25);
    }
}

#[test]
fn hidden_imports_follow_stable_ids_and_stay_scoped_to_their_pack_and_memory() {
    let mut source = pack();
    source.origin = Origin::Imported;
    let hidden = source.with_dismissed(std::slice::from_ref(&source.maps[0].map_id)).unwrap();
    let mut other = source.clone();
    other.pack_id = new_id();
    other.preserve_hidden(&hidden);
    assert_eq!(other.maps, source.maps);
    assert!(other.dismissed.is_empty());

    let mut refreshed = source.clone();
    let mut another = source.maps[0].clone();
    another.element_id = "e2".into();
    another.map_id = new_id();
    refreshed.maps.push(another.clone());
    refreshed.maps[0].address += 8;
    refreshed.preserve_hidden(&hidden);
    assert_eq!(refreshed.map(&another.map_id), Some(&another));
    assert_eq!(refreshed.dismissed[0].map.address, source.maps[0].address + 8);
}
