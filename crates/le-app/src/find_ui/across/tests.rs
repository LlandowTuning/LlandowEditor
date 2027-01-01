use super::*;
use crate::services::extensions::tests::TempDir;
use le_core::maps::Origin;
use le_core::project::VersionProps;
use le_core::{DataMode, Image};

fn plan(across: Across, text: &str, element: Option<&str>, set: impl FnOnce(&mut FindDialog)) -> Result<Plan, String> {
    let mut d = FindDialog { across, ..FindDialog::default() };
    d.set_text(text);
    set(&mut d);
    let mut grid = HexGrid::new(Image::new(vec![0; 64]));
    grid.set_mode(DataMode::U8);
    d.start_wide(&mut grid, element);
    match d.wide.results.take() {
        Some(Err(e)) => Err(e),
        _ => Ok(d.wide.take_plan().unwrap()),
    }
}

fn window(id: u64, bytes: Vec<u8>) -> WindowImage {
    WindowImage { id, session: ImageSession::new(), revision: 0, name: format!("W{id}"), original: bytes.clone(), bytes, maps: Vec::new() }
}

fn summary(r: &Results) -> Vec<(&str, &[usize])> {
    r.groups.iter().map(|g| (g.name.as_str(), g.offsets.as_slice())).collect()
}

static GO: AtomicBool = AtomicBool::new(false);

#[test]
fn windows_share_one_limit_and_say_when_it_is_reached() {
    let p = plan(Across::Windows, "aa", None, |_| {}).unwrap();
    let images = || vec![window(1, vec![0xAA, 0, 0xAA]), window(2, vec![0; 4]), window(3, vec![0, 0xAA, 0xAA])];
    let all = search_windows(&p, images(), 10, &GO);
    assert_eq!(summary(&all), [("W1", &[0usize, 2][..]), ("W3", &[1, 2])]);
    assert_eq!((all.searched, all.total, all.truncated), (3, 3, false));
    let exact = search_windows(&p, images(), 4, &GO);
    assert_eq!((exact.hits(), exact.truncated), (4, false), "nothing was left out");
    let cut = search_windows(&p, images(), 3, &GO);
    assert_eq!((cut.hits(), cut.truncated), (3, true));
    let early = search_windows(&p, images(), 2, &GO);
    assert_eq!((early.hits(), early.searched, early.truncated), (2, 1, true), "two windows were not read");
    assert_eq!(search_windows(&p, images(), 10, &AtomicBool::new(true)).searched, 0);
}

#[test]
fn a_scope_that_cannot_be_searched_says_why() {
    assert!(plan(Across::Versions, "aa", None, |_| {}).err().unwrap().contains("not in a project"));
    assert!(plan(Across::Windows, "aa", None, |d| d.in_selection = true).err().unwrap().contains("belongs to one window"));
    assert!(plan(Across::Windows, "zz", None, |_| {}).err().unwrap().contains("not hex"));
    let ranged = |d: &mut FindDialog| {
        d.range_on = true;
        d.range_from = "x".into();
    };
    assert!(plan(Across::Windows, "aa", None, ranged).err().unwrap().contains("two hex addresses"));
    let mut d = FindDialog { across: Across::Versions, tab: Tab::Difference, ..FindDialog::default() };
    assert_eq!(d.reach(), Across::Here, "differences belong to this window");
    d.tab = Tab::Hex;
    assert_eq!(d.reach(), Across::Versions);
}

/// An Original of zeros, "One" with AA at 0x10 and 0x40 and "Two" with AA at 0x40.
fn project(dir: &TempDir) -> Project {
    let mut p = Project::create(&dir.0.join("Car.ltproj"), "Car", vec![0; 4096]).unwrap();
    let base = p.root_version_id().to_owned();
    let mut bytes = vec![0; 4096];
    (bytes[0x10], bytes[0x40]) = (0xAA, 0xAA);
    let one = p.import_version(&base, 0, bytes.clone(), VersionProps::named("One")).unwrap();
    bytes[0x10] = 0;
    p.import_version(&one, 0, bytes, VersionProps::named("Two")).unwrap();
    p
}

#[test]
fn every_version_is_rebuilt_and_searched_while_the_editor_holds_the_project() {
    let dir = TempDir::new("wide-versions");
    let mut p = project(&dir);
    p.write(0, 0x20, &[0xAA]).unwrap();
    let element = p.active_element().element_id.clone();
    let search = plan(Across::Versions, "aa", Some(&element), |_| {}).unwrap();
    let r = search_versions(&search, p.root(), 0, &[], 100, &GO).unwrap();
    assert_eq!(summary(&r), [("One (2)", &[0x10usize, 0x40][..]), ("Two (3)", &[0x40])], "the unsaved edit is not a version");
    assert_eq!((r.total, r.searched, r.truncated), (3, 3, false));
    let one = p.versions().versions[1].version_id.clone();
    assert_eq!(r.groups[0].target, Target::Version(one));
    let ranged = plan(Across::Versions, "aa", Some(&element), |d| {
        d.range_on = true;
        d.range_to = "1F".into();
    });
    let r = search_versions(&ranged.unwrap(), p.root(), 0, &[], 100, &GO).unwrap();
    assert_eq!(summary(&r), [("One (2)", &[0x10usize][..])]);
    let other = plan(Across::Versions, "aa", Some("other"), |_| {}).unwrap();
    assert!(search_versions(&other, p.root(), 0, &[], 100, &GO).is_err(), "never another memory's bytes");
}

#[test]
fn a_damaged_version_is_named_and_the_rest_are_searched() {
    let dir = TempDir::new("wide-damaged");
    let p = project(&dir);
    let element = p.active_element().element_id.clone();
    let two = p.versions().versions[2].version_id.clone();
    let root = p.root().to_owned();
    drop(p);
    std::fs::write(root.join(le_core::project::blob_file(&two, &element)), b"broken").unwrap();
    let _ = std::fs::remove_dir_all(root.join(le_core::project::CACHE_DIR));
    let search = plan(Across::Versions, "aa", Some(&element), |_| {}).unwrap();
    let r = search_versions(&search, &root, 0, &[], 100, &GO).unwrap();
    assert_eq!(summary(&r), [("One (2)", &[0x10usize, 0x40][..])]);
    assert_eq!(r.errors.len(), 1);
    assert!(r.errors[0].starts_with("Two (3) could not be read."), "{}", r.errors[0]);
}

#[test]
fn map_filters_judge_each_version_by_its_own_bytes() {
    let dir = TempDir::new("wide-maps");
    let mut p = project(&dir);
    let element = p.active_element().element_id.clone();
    let mut pack = Pack::new("Maps", Origin::User);
    pack.maps.push(MapDef::new("Low", &element, 0x10, 4, 1, DataMode::U8));
    pack.maps.push(MapDef::new("High", &element, 0x40, 4, 1, DataMode::U8));
    let open = vec![(pack.pack_id.clone(), pack.maps[0].map_id.clone())];
    p.save_pack(pack).unwrap();
    let run = |text: &str, set: fn(&mut FindDialog)| {
        let search = plan(Across::Versions, text, Some(&element), set).unwrap();
        let maps = search.maps(&p, &element, &open);
        let r = search_versions(&search, p.root(), 0, &maps, 100, &GO).unwrap();
        r.groups.into_iter().map(|g| (g.name, g.offsets)).collect::<Vec<_>>()
    };
    let inside_open = |d: &mut FindDialog| (d.map_where, d.only_open) = (MapWhere::Inside, true);
    assert_eq!(run("aa", inside_open), [("One (2)".to_owned(), vec![0x10])]);
    let changed = |d: &mut FindDialog| (d.map_where, d.changes) = (MapWhere::Inside, ChangeScope::Changed);
    assert_eq!(
        run("00 00 00", changed),
        [("One (2)".to_owned(), vec![0x11, 0x41]), ("Two (3)".to_owned(), vec![0x41])],
        "Low is unchanged in Two"
    );
    assert!(run("aa", |d| d.map_where = MapWhere::Outside).is_empty());
    let search = plan(Across::Versions, "aa", Some(&element), |d| d.map_where = MapWhere::Outside).unwrap();
    assert_eq!(search.maps(&p, &element, &[]).len(), 2);
    assert!(search.maps(&p, "other", &[]).is_empty(), "another memory's maps never count");
}

#[test]
fn a_saved_search_keeps_its_scope() {
    let mut d = FindDialog { across: Across::Versions, ..FindDialog::default() };
    d.set_text("aa");
    let mut grid = HexGrid::new(Image::new(vec![0; 16]));
    let text = serde_json::to_string(&d.across).unwrap();
    assert_eq!(serde_json::from_str::<Across>(&text).unwrap(), Across::Versions);
    d.start_wide(&mut grid, Some("e"));
    assert!(d.wide.busy());
    d.carry_out_wide(&mut grid, Some("e"), Asks { clear: true, ..Asks::default() });
    assert!(!d.wide.busy() && d.text().is_empty());
}
