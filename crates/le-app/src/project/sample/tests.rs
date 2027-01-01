use super::*;
use le_core::Image;

/// The shown values of a map, row by row.
fn values(map: &MapDef, image: &Image) -> Vec<f64> {
    (0..map.rows as usize).flat_map(|r| (0..map.columns as usize).filter_map(move |c| map.value_at(image, r, c))).collect()
}

fn named<'a>(pack: &'a Pack, name: &str) -> &'a MapDef {
    pack.maps.iter().find(|m| m.name == name).unwrap()
}

#[test]
fn the_generator_makes_the_same_bytes_and_definitions_every_time() {
    assert_eq!(image(), image());
    assert_eq!(image().len(), LEN);
    assert_eq!(changes(), changes());
    let shape = |p: Pack| p.maps.into_iter().map(|m| (m.name, m.address, m.columns, m.rows, m.storage)).collect::<Vec<_>>();
    assert_eq!(shape(pack("a")), shape(pack("a")));
}

#[test]
fn the_maps_read_back_the_values_intended() {
    let pack = pack("a");
    pack.validate().unwrap();
    let image = Image::new(image());

    let fuel = named(&pack, "Sample fuel map");
    let v = values(fuel, &image);
    assert_eq!(v.len(), 256);
    // Row 0, column 7: (150 + 60 + 120 * 4 / 8) / 100.
    assert!((v[7] - 2.70).abs() < 1e-9, "{}", v[7]);
    assert!(v.iter().all(|v| (1.0..15.0).contains(v)));
    // Fuel rises with load in every column.
    assert!((0..240).all(|i| v[i + 16] > v[i]));
    assert_eq!(fuel.x_axis.values(16, &image), RPM.map(f64::from));
    assert_eq!(fuel.y_axis.values(16, &image), (1..=16).map(|i| f64::from(i * 10)).collect::<Vec<_>>());

    let torque = values(named(&pack, "Sample torque limit"), &image);
    assert_eq!(torque.len(), 16);
    assert!((torque[7] - 260.0).abs() < 1e-9);
    assert_eq!(values(named(&pack, "Sample idle speed"), &image), [850.0]);

    let ignition = named(&pack, "Sample ignition map");
    let v = values(ignition, &image);
    assert_eq!((v.len(), v[0], v[63]), (64, 10.0, 15.25));
    assert_eq!(ignition.x_axis.values(8, &image), SMALL_RPM.map(f64::from));
}

#[test]
fn every_change_raises_a_cell_of_a_map() {
    let before = image();
    let changes = changes();
    assert_eq!(changes.len(), 16 + 3 + 4);
    let pack = pack("a");
    for (at, bytes) in changes {
        assert!(bytes.as_slice() > &before[at..at + bytes.len()]);
        assert!(pack.maps.iter().any(|m| m.contains_cell_byte(at)), "{at:#x}");
    }
}

#[test]
fn the_sample_has_the_maps_and_two_versions_and_is_made_once() {
    let dir = tempfile::tempdir().unwrap();
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
    let path = open_or_create(dir.path()).unwrap();
    assert_eq!(path, dir.path().join("Sample project.ltproj"));
    {
        let project = Project::open(&path).unwrap();
        assert_eq!(project.manifest().name, "Sample project");
        assert_eq!(project.manifest().properties.get("notes").map(String::as_str), Some(NOTE));
        let versions = &project.versions().versions;
        assert_eq!(versions.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Original", "Sample changes"]);
        assert_eq!(project.versions().working_base_version_id, versions[1].version_id);
        assert!(!project.has_unsaved_edits());
        assert_eq!(project.original(0), Some(&image()[..]));
        let changed = project.working(0).unwrap().iter().zip(image()).filter(|(a, b)| **a != *b).count();
        assert!(changed >= 23, "{changed}");
        assert_eq!(project.pack_list().flat_map(|(p, _)| &p.maps).count(), 4);
    }
    assert_eq!(open_or_create(dir.path()).unwrap(), path);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn another_project_with_the_name_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let theirs = dir.path().join("Sample project.ltproj");
    drop(Project::create(&theirs, "Sample project", vec![1; 64]).unwrap());
    let ours = open_or_create(dir.path()).unwrap();
    assert_eq!(ours, dir.path().join("Sample project 2.ltproj"));
    assert_eq!(Project::open(&theirs).unwrap().original(0), Some(&[1u8; 64][..]));
    assert_eq!(open_or_create(dir.path()).unwrap(), ours);
    // The one already made is found even after the other has gone.
    std::fs::rename(&theirs, dir.path().join("Elsewhere.ltproj")).unwrap();
    assert_eq!(open_or_create(dir.path()).unwrap(), ours);
}

#[test]
fn a_projects_folder_that_cannot_be_used_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("not-a-folder");
    std::fs::write(&file, b"x").unwrap();
    assert!(!open_or_create(&file).unwrap_err().is_empty());
}

#[test]
fn choosing_the_sample_opens_it_with_its_maps_and_versions_and_twice_makes_one() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = eframe::egui::Context::default();
    let mut app = crate::tests::app(&ctx);
    app.settings.projects_root = Some(dir.path().to_path_buf());
    for _ in 0..2 {
        app.choose(crate::app::start::Choice::Sample);
        let project = app.project.as_ref().expect("the sample is open");
        assert_eq!(project.manifest().name, NAME);
        assert!(project.is_writable());
        assert_eq!(project.versions().versions.len(), 2);
        assert_eq!(project.pack_list().flat_map(|(p, _)| &p.maps).count(), 4);
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
