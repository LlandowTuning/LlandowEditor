use super::*;
use std::fs;

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("le-consolidate-{}", new_id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = remove_tree(&self.0);
    }
}

fn dual(path: &Path, second: u8) -> Project {
    let mut p = Project::create(path, "ECU", vec![1; 16]).unwrap();
    let mut aux = p.manifest.elements[0].clone();
    let mut hash = p.versions.versions[0].elements[&aux.element_id].clone();
    let image = vec![second; 16];
    aux.name = "EEPROM".into();
    aux.element_id = new_id();
    aux.regions[0].region_id = new_id();
    hash.sha256 = sha256_hex(&image);
    aux.sha256 = hash.sha256.clone();
    p.versions.versions[0].elements.insert(aux.element_id.clone(), hash);
    fs::write(path.join("elements").join(format!("{}.bin", aux.element_id)), image).unwrap();
    p.manifest.elements.push(aux);
    p.write_json(MANIFEST, &p.manifest.clone()).unwrap();
    p.write_json(VERSIONS, &p.versions.clone()).unwrap();
    drop(p);
    Project::open(path).unwrap()
}

#[test]
fn all_memories_and_regions_must_match_even_if_flash_is_identical() {
    let dir = Folder::new();
    let paths = [dir.0.join("a.ltproj"), dir.0.join("b.ltproj"), dir.0.join("c.ltproj")];
    drop(dual(&paths[0], 3));
    drop(dual(&paths[1], 7));
    let mut p = dual(&paths[2], 3);
    p.manifest.elements[1].regions[0].start = 1024;
    p.write_json(MANIFEST, &p.manifest.clone()).unwrap();
    drop(p);
    for index in [1, 2] {
        let error = Consolidation::preview(&[paths[0].clone(), paths[index].clone()], |_| Ok(())).unwrap_err();
        assert!(error.contains("EEPROM"), "{error}");
    }
}

#[test]
fn unique_revisions_rebuild_with_renames_and_duplicate_provenance_and_unchanged_sources() {
    let dir = Folder::new();
    let paths = [dir.0.join("a.ltproj"), dir.0.join("b.ltproj")];
    let mut snapshots = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let mut p = dual(path, 3);
        let base = p.root_version_id().to_owned();
        p.import_version(&base, 1, vec![6 + i as u8; 16], VersionProps::named("Tune")).unwrap();
        p.import_version(&base, 0, vec![9; 16], VersionProps::named("Other")).unwrap();
        snapshots.push(snapshot(&p).unwrap());
    }
    let plan = Consolidation::preview(&paths, |_| Ok(())).unwrap();
    assert_eq!(plan.revisions().len(), 4);
    assert_eq!(plan.revisions()[3].name, "Tune (2)");
    assert_eq!(plan.revisions()[2].origins.len(), 2);
    let target = dir.0.join("out.ltproj");
    plan.create(&target, |_| Ok(())).unwrap();
    let p = read(&target).unwrap();
    assert_eq!(p.verify_versions().unwrap(), 8);
    assert_eq!(p.rebuild_version(&p.versions.versions[3].version_id, 1).unwrap(), vec![7; 16]);
    assert_eq!(p.versions.versions[2].extra["consolidatedFrom"].as_array().unwrap().len(), 2);
    assert!(plan.create(&target, |_| Ok(())).is_err());
    for (s, path) in snapshots.iter().zip(paths.iter()) {
        assert_eq!(&snapshot(&read(path).unwrap()).unwrap(), s);
    }
}

#[test]
fn stale_cancelled_or_nested_targets_never_replace_a_project() {
    let dir = Folder::new();
    let paths = [dir.0.join("a.ltproj"), dir.0.join("b.ltproj")];
    for path in &paths {
        drop(dual(path, 3));
    }
    let plan = Consolidation::preview(&paths, |_| Ok(())).unwrap();
    let target = dir.0.join("out.ltproj");
    assert!(plan.create(&paths[0].join("nested.ltproj"), |_| Ok(())).is_err());
    assert!(plan.create(&target, |n| if n > 0 { Err("Stopped".into()) } else { Ok(()) }).is_err());
    assert!(!target.exists());
    let mut p = Project::open(&paths[1]).unwrap();
    p.set_property("clientName", "Another client").unwrap();
    assert!(plan.create(&target, |_| Ok(())).unwrap_err().contains("changed"));
    assert!(!target.exists());
}
