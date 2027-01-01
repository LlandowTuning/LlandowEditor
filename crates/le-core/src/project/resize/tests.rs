//! Test metadata planning directly without creating a project or writing files.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::{Error, Geometry, Resize, Target};
use crate::checksum::{Algorithm, Block, ChecksumsFile, Order, Storage};
use crate::formats::{FileFormat, Layout};
use crate::maps::{Dismissed, MapDef, Memory, MemoryRegion, Origin, Pack};
use crate::patches::{PatchDef, PatchEntry};
use crate::preflight::mirrors::{self, End, Rule, Rules};
use crate::project::{Backing, Bookmark, CommentsFile, Manifest, Project, Version};
use crate::symbols::Symbol;
use crate::{DataMode, Image};

fn target(front: i64, back: i64) -> Target<'static> {
    Target { id: "flash", index: 0, alone: true, geo: Geometry::new(64, Resize { front, back, fill: 0xFF }).unwrap() }
}

#[test]
fn image_regions_keep_logical_addresses_and_extension_fields() {
    let manifest: Manifest = serde_json::from_value(json!({
        "schemaVersion": 1, "projectId": "p", "name": "p", "createdAt": "",
        "createdBy": {"app":"test", "version":"1"}, "writtenBy": {"app":"test", "version":"1"},
        "elements": [{"elementId":"flash", "name":"Flash", "length":64, "sha256":"", "regions":[
            {"regionId":"whole", "kind":"Flash", "start":0, "length":64, "backing":{"type":"image","offset":0}},
            {"regionId":"gone", "kind":"Code", "start":100, "length":4, "backing":{"type":"image","offset":0}},
            {"regionId":"part", "kind":"Code", "start":120, "length":8, "backing":{"type":"image","offset":4,"vendor":"x"}},
            {"regionId":"ram", "kind":"Ram", "start":200, "length":4, "backing":{"type":"none","vendor":"y"}}
        ]}]
    }))
    .unwrap();
    let result = target(-8, -4).manifest(manifest.clone()).unwrap();
    let image = &result.elements[0];
    assert_eq!(image.length, 52);
    assert_eq!(image.regions.len(), 3);
    assert_eq!(image.regions[0].length, 52);
    let part = &image.regions[1];
    assert_eq!((part.start, part.length), (124, 4));
    let Backing::Image { offset, extra } = &part.backing else { panic!("expected image backing") };
    assert_eq!(*offset, 0);
    assert_eq!(extra["vendor"], "x");
    assert_eq!(image.regions[2], manifest.elements[0].regions[3]);

    // The whole-image region would now overlap the next region.
    assert!(matches!(target(0, 40).manifest(manifest), Err(Error::VersionRefused(_))));
}

#[test]
fn only_text_layouts_move_and_invalid_placement_names_the_version() {
    let version = |id: &str, layout: Option<Layout>| -> Version {
        serde_json::from_value(json!({
            "versionId":id, "name":id, "createdAt":"",
            "elements":{"flash":{"length":64,"sha256":"","fileLayout":layout}}
        }))
        .unwrap()
    };
    let versions = [version("binary", None), version("hex", Some(Layout::new(FileFormat::IntelHex, 16, 64)))];
    let layouts = target(8, -4).layouts(&versions).unwrap();
    assert_eq!(layouts.len(), 1);
    assert_eq!((layouts["hex"].base_address, layouts["hex"].span()), (8, 68));
    assert!(matches!(target(17, 0).layouts(&versions), Err(Error::VersionRefused(s)) if s.starts_with("hex:")));
}

#[test]
fn removed_symbol_references_are_cleared_in_its_pack_only() {
    let mut first = Pack::new("First", Origin::User);
    first.symbols.push(Symbol::file("input", "Cut", "flash", 6, DataMode::U16HiLo));
    let mut map = MapDef::new("Other element", "eeprom", 4, 2, 2, DataMode::U8);
    map.inputs.x = Some("input".to_string());
    first.maps.push(map);
    let mut second = first.clone();
    second.symbols[0].element_id = "eeprom".into();
    let packs = [first, second];

    let changes = target(-7, 0).definitions(&packs);
    assert_eq!(changes.packs.len(), 1);
    assert_eq!(changes.symbols.removed, ["Cut"]);
    assert_eq!(changes.maps.moved, 0);
    let (index, pack) = &changes.packs[0];
    assert_eq!(*index, 0);
    assert_eq!(pack.maps[0].address, 4);
    assert_eq!(pack.maps[0].inputs.x, None);
    assert_eq!(packs[0].maps[0].inputs.x.as_deref(), Some("input"));
    assert!(target(0, 4).definitions(&packs).packs.is_empty());
}

#[test]
fn clip_file_notes_and_leave_other_comment_shapes_untouched() {
    let file: CommentsFile = serde_json::from_value(json!({
        "schemaVersion":1, "vendor":42, "comments":[
            {"noteId":"clip", "elementId":"flash", "offset":6, "length":4, "vendor":[1,2]},
            {"noteId":"cut", "elementId":"flash", "offset":1},
            {"noteId":"ram", "elementId":"flash", "space":"ram", "offset":3},
            {"noteId":"overflow", "elementId":"flash", "offset":u64::MAX, "length":4},
            {"noteId":"other", "elementId":"eeprom", "offset":3},
            ["unknown", "flash", "file", 2, 1]
        ]
    }))
    .unwrap();
    let changes = target(-8, 0).comments(file.clone());
    assert_eq!((changes.moved, changes.removed), (1, 1));
    let result = changes.replacement.unwrap();
    assert_eq!(result.extra["vendor"], 42);
    assert_eq!(result.comments[0], json!({"noteId":"clip","elementId":"flash","offset":0,"length":2,"vendor":[1,2]}));
    assert_eq!(result.comments[1..], file.comments[2..]);
    assert!(target(0, 2).comments(file).replacement.is_none());
}

#[test]
fn bookmarks_are_whole_bytes_and_only_the_target_moves() {
    let marks = [Bookmark::in_file(1, "flash", 7), Bookmark::in_file(2, "flash", 8), Bookmark::in_file(3, "eeprom", 7)];
    let changes = target(-8, 0).bookmarks(&marks);
    assert_eq!((changes.moved, changes.removed), (1, 1));
    assert_eq!(changes.replacement.unwrap(), [Bookmark::in_file(2, "flash", 0), marks[2].clone()]);
    assert!(target(0, 2).bookmarks(&marks).replacement.is_none());
}

#[test]
fn checksum_complement_must_fit_and_implicit_blocks_belong_to_the_first_element() {
    let mut file = ChecksumsFile::new();
    for with_complement in [false, true] {
        let storage = Storage { offset: 56, order: Order::Little, with_complement };
        file.blocks.push(Block::new("Block", Algorithm::MULTIPOINT, vec![8..16, 32..40], storage));
    }
    let second = Target { index: 1, ..target(-8, -1) };
    assert!(second.checksums(file.clone()).is_none());
    let result = target(-8, -1).checksums(file).unwrap();
    assert_eq!(result.blocks.len(), 1);
    let block = &result.blocks[0];
    assert!(!block.storage.with_complement);
    assert_eq!(block.storage.offset, 48);
    assert_eq!(block.ranges[1].range(), 24..32);
}

#[test]
fn identity_updates_every_matching_version_and_preserves_unplaced_evidence() {
    let implicit = json!({"result":{"evidence":[{"offset":9,"value":"ABC"},{"offset":7,"length":2,"value":"cut"}]}});
    let explicit = json!({"elementId":"flash","result":{"evidence":[{"offset":8,"length":1}]}});
    let other = json!({"elementId":"eeprom","result":{"evidence":[{"offset":3,"length":1}]}});
    let file = json!({"versions":{"v1":implicit, "v2":explicit, "v3":other}});
    let resized = target(-8, 0).version_identities(file).unwrap();
    assert_eq!(resized["versions"]["v1"]["result"]["evidence"], json!([{"offset":1,"value":"ABC"},{"value":"cut"}]));
    assert_eq!(resized["versions"]["v2"]["result"]["evidence"][0]["offset"], 0);
    assert_eq!(resized["versions"]["v3"], other);
    let second = Target { index: 1, ..target(-8, 0) };
    assert!(second.identity(implicit).is_none());
    assert!(second.identity(Value::Null).is_none());
}

fn patch(name: &str, element: &str, address: u64) -> PatchDef {
    PatchDef::new(name, element, vec![PatchEntry { address, original: Vec::new(), patched: vec![0xA5; 4] }])
}

#[test]
fn a_patch_without_original_bytes_still_changes_the_same_data() {
    let mut pack = Pack::new("Patches", Origin::User);
    pack.patches.push(patch("Mine", "flash", 0x100));
    pack.patches.push(patch("Elsewhere", "eeprom", 0x100));
    let old: Vec<u8> = (0..0x200).map(|i| (i % 251) as u8).collect();
    let target = Target { geo: Geometry::new(0x200, Resize { front: 0x1000, back: 0, fill: 0xFF }).unwrap(), ..target(1, 0) };

    let changes = target.definitions(std::slice::from_ref(&pack));
    let moved = &changes.packs[0].1.patches;
    assert_eq!((moved[0].entries[0].address, moved[1].entries[0].address), (0x1100, 0x100));

    let before = pack.patches[0].propose_apply(&Image::new(old.clone()), false).unwrap();
    let after = moved[0].propose_apply(&Image::new(target.geo.apply(&old)), false).unwrap();
    assert_eq!(after.patches.len(), 1);
    assert_eq!(after.patches[0].offset, before.patches[0].offset + 0x1000);
    assert_eq!((&after.patches[0].before, &after.patches[0].after), (&before.patches[0].before, &before.patches[0].after));
}

#[test]
fn a_patch_with_a_cut_run_is_removed_and_named() {
    let mut pack = Pack::new("Patches", Origin::User);
    let mut two = patch("Partly cut", "flash", 0x20);
    two.entries.push(PatchEntry { address: 6, original: Vec::new(), patched: vec![1; 4] });
    pack.patches.push(two);
    pack.patches.push(patch("Kept", "flash", 8));
    pack.patches.push(patch("Past the end", "flash", u64::MAX));

    let changes = target(-8, 0).definitions(&[pack]);
    assert_eq!(changes.patches.removed, ["Partly cut", "Past the end"]);
    assert_eq!(changes.patches.moved, 1);
    let left = &changes.packs[0].1.patches;
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].name.as_str(), left[0].entries[0].address), ("Kept", 0));
}

fn region(file_offset: u64, length: u64) -> MemoryRegion {
    MemoryRegion { name: "Flash".into(), file_offset, cpu_address: 0x8000 + file_offset, length }
}

#[test]
fn dismissed_maps_and_memory_regions_move_with_the_data() {
    let dismissed = |element: &str, address| Dismissed {
        map: MapDef::new("Hidden", element, address, 2, 2, DataMode::U8),
        dismissed_at: String::new(),
    };
    let mut pack = Pack::new("Hidden", Origin::Imported);
    pack.dismissed.push(dismissed("flash", 0x20));
    pack.dismissed.push(dismissed("flash", 2));
    pack.memory = Some(Memory { regions: vec![region(0x20, 0x10), region(4, 8), region(0, 4)], ram: Vec::new() });

    let changes = target(16, 0).definitions(std::slice::from_ref(&pack));
    let out = &changes.packs[0].1;
    assert_eq!((out.dismissed[0].map.address, out.dismissed[1].map.address), (0x30, 18));
    assert_eq!(out.memory.as_ref().unwrap().regions[0], MemoryRegion { file_offset: 0x30, ..region(0x20, 0x10) });

    // A cut map goes; a region keeps the part left, at the same processor addresses.
    let changes = target(-8, 0).definitions(std::slice::from_ref(&pack));
    let out = &changes.packs[0].1;
    assert_eq!(out.dismissed.len(), 1);
    assert_eq!(out.dismissed[0].map.address, 0x18);
    assert_eq!(
        out.memory.as_ref().unwrap().regions,
        [MemoryRegion { file_offset: 0x18, ..region(0x20, 0x10) }, MemoryRegion { file_offset: 0, cpu_address: 0x8008, ..region(4, 4) }]
    );
}

#[test]
fn memory_regions_of_another_or_an_unclear_element_stay() {
    let mut pack = Pack::new("Memory", Origin::Imported);
    pack.memory = Some(Memory { regions: vec![region(0x20, 0x100)], ram: Vec::new() });
    // Names nothing: it is the project's only element, or nobody knows which.
    let several = Target { alone: false, ..target(16, 0) };
    assert!(several.definitions(std::slice::from_ref(&pack)).packs.is_empty());
    // Growing at the end leaves a region longer than the file as it was.
    assert!(target(0, 16).definitions(std::slice::from_ref(&pack)).packs.is_empty());
    pack.patches.push(patch("Elsewhere", "eeprom", 0));
    assert!(target(16, 0).definitions(&[pack]).packs.is_empty());
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        Temp(std::env::temp_dir().join(format!("le-resize-{}.ltproj", crate::maps::new_id())))
    }

    fn project(&self) -> Project {
        Project::create(&self.0, "Resize", (0..0x200).map(|i| (i % 251) as u8).collect()).unwrap()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_report_names_removed_patches_and_the_saved_pack_has_the_rest() {
    let temp = Temp::new();
    let mut p = temp.project();
    let element = p.active_element().element_id.clone();
    let mut pack = Pack::new("Patches", Origin::User);
    pack.patches.push(patch("Cut", &element, 2));
    pack.patches.push(patch("Kept", &element, 0x40));
    let id = pack.pack_id.clone();
    p.save_pack(pack).unwrap();

    let r = Resize { front: -16, back: 0, fill: 0 };
    let preview = p.resize_preview(0, r).unwrap();
    let report = p.resize_element(0, r).unwrap();
    assert_eq!((preview.patches_moved, &preview.patches_removed), (report.patches_moved, &report.patches_removed));
    assert_eq!((report.patches_moved, report.patches_removed), (1, vec!["Cut".to_string()]));
    drop(p);
    let p = Project::open(&temp.0).unwrap();
    let patches = &p.pack(&id).unwrap().patches;
    assert_eq!((patches.len(), patches[0].entries[0].address), (1, 0x30));
}

fn mirror(name: &str, element: &str, from: usize, to: usize) -> Rule {
    let end = |offset| End { element: element.into(), offset };
    Rule { name: name.into(), from: end(from), to: end(to), length: 8 }
}

fn save_mirrors(p: &Project, rules: Vec<Rule>) {
    let empty = Rules::read(p).unwrap();
    Rules { schema_version: 1, rules }.save(p, &empty).unwrap();
}

/// The preflight's mirror findings, which name the offsets and bytes compared.
fn differences(p: &Project) -> Vec<String> {
    let review = mirrors::check(p, p.working(0).unwrap());
    review.findings.values().flat_map(|g| g.examples.iter().map(|e| e.1.clone())).collect()
}

#[test]
fn mirror_pairs_move_with_the_data() {
    let temp = Temp::new();
    let mut p = temp.project();
    let element = p.active_element().element_id.clone();
    save_mirrors(&p, vec![mirror("Backup", &element, 0x20, 0x80)]);
    let before = differences(&p);
    assert_eq!(before, [format!("Backup · {element} + 20h = 20, {element} + 80h = 80")]);

    let report = p.resize_element(0, Resize { front: 0x10, back: 0, fill: 0 }).unwrap();
    assert_eq!(differences(&p), [format!("Backup · {element} + 30h = 20, {element} + 90h = 80")]);
    assert_eq!((report.mirrors_moved, report.mirrors_removed.len()), (1, 0));
    assert!(report.backup.join("files").join(mirrors::FILE).exists());
}

#[test]
fn a_mirror_pair_with_a_cut_byte_is_removed_and_named() {
    let temp = Temp::new();
    let mut p = temp.project();
    let element = p.active_element().element_id.clone();
    let elsewhere = mirror("Elsewhere", "eeprom", 0, 8);
    save_mirrors(&p, vec![mirror("Source cut", &element, 0x0C, 0x80), mirror("Copy cut", &element, 0x80, 4), elsewhere.clone()]);

    let r = Resize { front: -0x10, back: 0, fill: 0 };
    let preview = p.resize_preview(0, r).unwrap();
    let report = p.resize_element(0, r).unwrap();
    assert_eq!(preview.mirrors_removed, report.mirrors_removed);
    assert_eq!(report.mirrors_removed, ["Source cut", "Copy cut"]);
    assert_eq!(report.mirrors_moved, 0);
    assert_eq!(Rules::read(&p).unwrap().rules, [elsewhere]);
}
