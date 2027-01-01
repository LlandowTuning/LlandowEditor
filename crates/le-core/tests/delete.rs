//! Deleting a project from the list, and setting its properties.

use std::collections::BTreeMap;
use std::path::PathBuf;

use le_core::index;
use le_core::project::{DELETED_DIR, Error, Project, delete_project};

fn temp_root() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lt-delete-{}-{}", std::process::id(), le_core::maps::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_deleted_project_moves_aside_and_leaves_the_list() {
    let root = temp_root();
    let p = root.join("Golf.ltproj");
    drop(Project::create(&p, "Golf", vec![7u8; 4096]).unwrap());
    let other = root.join("Volvo.ltproj");
    drop(Project::create(&other, "Volvo", vec![1u8; 4096]).unwrap());
    let moved = delete_project(&p, &root).unwrap();
    assert!(!p.exists());
    assert!(moved.starts_with(root.join(DELETED_DIR)));
    assert!(moved.file_name().unwrap().to_string_lossy().starts_with("Golf.ltproj.deleted-"));
    assert!(moved.join("project.json").is_file(), "nothing was removed");
    let listed = index::find_projects(&root);
    assert_eq!(listed, vec!["Volvo.ltproj".to_string()], "the deleted one is not listed");
    // Renamed back, it opens as before.
    std::fs::rename(&moved, &p).unwrap();
    assert_eq!(Project::open(&p).unwrap().working(0).unwrap()[0], 7);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_project_open_for_writing_is_not_deleted() {
    let root = temp_root();
    let p = root.join("Open.ltproj");
    let open = Project::create(&p, "Open", vec![0u8; 4096]).unwrap();
    assert!(matches!(delete_project(&p, &root), Err(Error::ReadOnly(_))));
    assert!(p.join("project.json").is_file());
    drop(open);
    assert!(delete_project(&root.join("Not a project"), &root).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn properties_are_set_together_and_empty_ones_removed() {
    let root = temp_root();
    let p = root.join("P.ltproj");
    let mut project = Project::create(&p, "P", vec![0u8; 4096]).unwrap();
    project.set_property("make", "Volvo").unwrap();
    let mut values = BTreeMap::new();
    values.insert("make".to_string(), " ".to_string());
    values.insert("vin".to_string(), "WVWZZZAUZFW000001".to_string());
    project.set_properties(&values).unwrap();
    drop(project);
    let again = Project::open(&p).unwrap();
    let props = &again.manifest().properties;
    assert_eq!(props.get("vin").map(String::as_str), Some("WVWZZZAUZFW000001"));
    assert!(!props.contains_key("make"));
    drop(again);
    let _ = std::fs::remove_dir_all(&root);
}
