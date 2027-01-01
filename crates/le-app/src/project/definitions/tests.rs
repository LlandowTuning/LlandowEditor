use super::*;
use crate::services::extensions::tests::TempDir;
use le_core::maps::{MapDef, Origin, Pack};

fn stock() -> Vec<u8> {
    (0..4096u32).map(|i| (i * 7 + i / 64) as u8).collect()
}

/// A definition file with this many maps for a file described by `target`.
fn definition(path: &Path, name: &str, maps: usize, target: ltdef::Target) {
    let mut pack = Pack::new(name, Origin::User);
    pack.maps.extend((0..maps).map(|i| MapDef::new(&format!("Map {i}"), "main", 64 * i as u64, 4, 2, le_core::DataMode::U8)));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, ltdef::write(&pack, None, target, None)).unwrap();
}

fn target_for(bytes: &[u8]) -> ltdef::Target {
    ltdef::Target { length: bytes.len() as u64, sha256: fsio::sha256_hex(bytes), ..Default::default() }
}

fn own(software_number: &str) -> Own {
    Own {
        element_id: "main".into(),
        element_name: "Main".into(),
        original: stock(),
        software_number: software_number.into(),
        software_version: String::new(),
    }
}

#[test]
fn a_definition_for_this_file_is_offered_and_one_for_another_file_is_not() {
    let dir = TempDir::new("definitions-look");
    let folder = dir.0.join("definitions");
    let memory = dir.0.join("memory").join("0123.definitions.json");
    let other = vec![9; 4096];
    definition(&folder.join("vw").join("golf.ltdef"), "Golf", 3, target_for(&stock()));
    definition(&folder.join("other.ltdef"), "Other", 5, target_for(&other));
    // No hash: the same length and software number, and the bytes it checks are there.
    let software = |number: &str, checked: u8| ltdef::Target {
        length: 4096,
        software_number: number.into(),
        checks: vec![ltdef::Check { address: 1, bytes: format!("{checked:02x}") }],
        ..Default::default()
    };
    definition(&folder.join("by software.ltdef"), "By software", 2, software("1037 abc", stock()[1]));
    definition(&folder.join("moved.ltdef"), "Moved", 2, software("1037ABC", stock()[1] ^ 0xFF));
    definition(&folder.join("another software.ltdef"), "Another software", 2, software("1037XYZ", stock()[1]));
    std::fs::write(folder.join("broken.ltdef"), b"not a definition").unwrap();
    std::fs::write(folder.join("notes.txt"), b"ignored").unwrap();
    // Deeper than is looked into.
    let deep = (0..=DEEPEST).fold(folder.clone(), |p, i| p.join(format!("level {i}")));
    definition(&deep.join("deep.ltdef"), "Deep", 1, target_for(&stock()));
    let before = std::fs::read(folder.join("vw").join("golf.ltdef")).unwrap();

    let stop = AtomicBool::new(false);
    let found = look(&folder, Some(&memory), &own("1037ABC"), &stop);
    let rows: Vec<(&str, &str, usize)> = found.matches.iter().map(|m| (m.name.as_str(), m.folder.as_str(), m.maps)).collect();
    assert_eq!(rows, [("Golf", "vw", 3), ("By software", "", 2)]);
    assert_eq!(found.matches[0].how, How::SameFile);
    assert_eq!(matching(&found.matches[1].how), "same length and software 1037 abc");
    assert_eq!((found.files, found.unreadable, found.deeper, found.more_files, found.missing), (6, 1, true, false, false));
    assert_eq!(offer(&found.matches[..1]).unwrap(), "A definition for this file is in your definitions folder: Golf (3 maps).");
    assert_eq!(offer(&[]), None);

    // A project that knows no software number is offered the hash match only.
    assert_eq!(look(&folder, Some(&memory), &own(""), &stop).matches.len(), 1);

    // The second look goes by the memory and gives the same; a file that was
    // changed since is read again, whatever was remembered of it.
    assert!(memory.is_file());
    assert_eq!(look(&folder, Some(&memory), &own("1037ABC"), &stop), found);
    definition(&folder.join("vw").join("golf.ltdef"), "Golf for another file", 30, target_for(&other));
    let again = look(&folder, Some(&memory), &own("1037ABC"), &stop);
    assert_eq!(again.matches.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["By software"]);
    // A damaged memory is nothing known, not an error.
    std::fs::write(&memory, b"{").unwrap();
    assert_eq!(look(&folder, Some(&memory), &own("1037ABC"), &stop), again);

    // Nothing was written into the folder by any of this.
    std::fs::write(folder.join("vw").join("golf.ltdef"), &before).unwrap();
    let names: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names.len(), 8, "{names:?}");

    // A folder that is not there says so.
    assert!(look(&dir.0.join("gone"), None, &own(""), &stop).missing);
}

#[test]
fn choosing_a_definition_starts_the_import_review_and_adds_no_map_before_it() {
    let dir = TempDir::new("definitions-take");
    let folder = dir.0.join("definitions");
    let own = dir.0.join("Own.ltproj");
    Project::create(&own, "Own", stock()).unwrap();
    let file = folder.join("golf.ltdef");
    definition(&file, "Golf", 2, target_for(&stock()));
    definition(&folder.join("other.ltdef"), "Other", 5, target_for(&[9; 4096]));
    let before = std::fs::read(&file).unwrap();

    let ctx = egui::Context::default();
    let mut app = crate::tests::app(&ctx);
    app.settings.definitions_folder = Some(folder.clone());
    // Opening a project without maps starts the look by itself.
    assert!(app.load_project(crate::ProjectTarget::Open(own)));
    for _ in 0..500 {
        app.poll_definitions(&ctx);
        if app.tools.definitions.found.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let found = app.tools.definitions.found.clone().expect("the look ends");
    assert_eq!(found.matches.len(), 1);
    assert_eq!(app.tools.definitions.line().as_deref(), Some("A definition for this file is in your definitions folder: Golf (2 maps)."));
    assert_eq!(app.project.as_ref().unwrap().pack_list().count(), 0, "finding a definition adds nothing");

    // A file that has gone since is refused, and no review begins.
    app.take_definition(hold(&folder.join("gone.ltdef")));
    assert!(app.tools.definitions.problem.is_some() && app.maps.reviewing().is_none());

    // The same file: the review knows it and asks for no tick. Nothing is added yet.
    app.take_definition(hold(&found.matches[0].path));
    assert_eq!(app.maps.reviewing(), Some((2, true)));
    assert_eq!(app.project.as_ref().unwrap().pack_list().count(), 0, "nothing is added before the review is accepted");
    assert_eq!(std::fs::read(&file).unwrap(), before, "the definition is only read");
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2, "nothing is written into the folder");
}
