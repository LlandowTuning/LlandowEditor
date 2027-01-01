use super::*;
use crate::checksum::{Complement, SumSpec, correct_output, read_multipoint_table};

/// A new folder of this test's own, taken away again when it is dropped.
struct Temp(std::path::PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("le-checksum-profiles-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A file with every checksum right, and its blocks: a multipoint table at
/// 0x10 that lists `0..0x10` and `0x30..0x40` with addresses from 80000h, and
/// a byte sum over `0x40..0x48` stored at 0x48.
fn file() -> (Vec<u8>, Vec<Block>) {
    let mut bytes: Vec<u8> = (0..0x50).collect();
    for (at, start, end) in [(0x10usize, 0x80000u32, 0x8000Fu32), (0x20, 0x80030, 0x8003F)] {
        bytes[at..at + 4].copy_from_slice(&start.to_le_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&end.to_le_bytes());
    }
    let mut blocks = read_multipoint_table(&bytes, 0x10, 2, 0x80000).unwrap();
    let sum = Algorithm::Sum(SumSpec::new(1, 8, Complement::None, Order::Big));
    blocks.push(Block::new("sum", sum, vec![0x40..0x48], Storage { offset: 0x48, order: Order::Big, with_complement: false }));
    let corrected = correct_output(&blocks, &bytes, Original::default(), &Registry::empty());
    assert!(corrected.refused.is_empty());
    (corrected.bytes, blocks)
}

fn target<'a>(bytes: &'a [u8], existing: &'a [Block]) -> Target<'a> {
    Target { bytes, untouched: None, original: Original::default(), existing }
}

fn setups(blocks: &[Block]) -> Vec<BlockSetup> {
    blocks.iter().map(BlockSetup::of).collect()
}

fn profile(tables: bool) -> Profile {
    let (bytes, blocks) = file();
    Profile::capture(" ME7 ", MadeFor::default(), &blocks, &bytes, tables)
}

#[test]
fn a_profile_sets_up_the_same_blocks_again_and_reads_its_table_from_each_file() {
    let (bytes, blocks) = file();
    let registry = Registry::empty();
    for tables in [true, false] {
        let profile = profile(tables);
        assert_eq!((profile.name.as_str(), profile.tables().count(), profile.block_count()), ("ME7", usize::from(tables), 3));
        let found = plan(&profile, &target(&bytes, &[]), &registry);
        let added = found.blocks();
        assert_eq!(setups(&added), setups(&blocks), "the same blocks as entered by hand");
        assert!(added.iter().all(|b| b.element_id.is_empty() && blocks.iter().all(|old| old.id != b.id)), "with ids of their own");
        assert_eq!(found.verdict(), Verdict::AllCorrect { blocks: 3 });
    }
    assert_eq!(profile(true).items[0], Item::MultipointTable(TableRef { address: 0x10, count: 2, base: 0x80000 }));
    // In the next file the table lists another range: the block follows that file.
    let mut next = bytes.clone();
    next[0x10..0x14].copy_from_slice(&0x80004u32.to_le_bytes());
    let found = plan(&profile(true), &target(&next, &[]), &registry);
    assert_eq!(found.rows[0].block.as_ref().unwrap().ranges, vec![Span { start: 4, end: 0x10 }]);
    assert!(found.rows[0].from_table && !found.rows[2].from_table);
    assert_eq!(plan(&profile(false), &target(&next, &[]), &registry).rows[0].block.as_ref().unwrap().ranges, blocks[0].ranges);
    // A block the user renamed is kept as entered, and so is what the table lists after it.
    let mut renamed = blocks.clone();
    renamed[0].name = "Boot".into();
    let kept = Profile::capture("ME7", MadeFor::default(), &renamed, &bytes, true);
    assert_eq!(kept.tables().count(), 0);
    assert_eq!(setups(&plan(&kept, &target(&bytes, &[]), &registry).blocks()), setups(&renamed));
}

#[test]
fn a_block_that_does_not_fit_is_left_out_and_the_verdict_goes_by_the_original() {
    let (bytes, blocks) = file();
    let registry = Registry::empty();
    // A smaller file: the last block lies outside it, or only its checksum does.
    let found = plan(&profile(false), &target(&bytes[..0x44], &[]), &registry);
    assert_eq!(found.rows[2].fit, Fit::Refused("it covers 40–47, past the end of this file".into()));
    assert_eq!((found.rows[2].now.clone(), found.rows[2].block.is_some()), (None, true));
    assert_eq!(setups(&found.blocks()), setups(&blocks[..2]));
    assert_eq!(found.verdict(), Verdict::Mixed { correct: 2, wrong: 1, unknown: 0 });
    let found = plan(&profile(false), &target(&bytes[..0x48], &[]), &registry);
    assert_eq!(found.rows[2].fit, Fit::Refused("its checksum is stored at 48, past the end of this file".into()));
    // A table entry that cannot be read is refused in the reader's words.
    let found = plan(&profile(true), &target(&bytes[..0x28], &[]), &registry);
    assert_eq!(found.rows[1].fit, Fit::Refused("entry 1 runs past the end of the file".into()));
    assert_eq!((found.rows[1].name.as_str(), found.rows[1].block.is_none(), found.blocks().len()), ("multipoint 2", true, 1));
    // A block that is there already is not added again; one that would store
    // into another block's checksum is refused.
    let clash = Block { ranges: vec![Span { start: 0x41, end: 0x48 }], ..blocks[2].clone() };
    let existing = [blocks[0].clone(), clash];
    let found = plan(&profile(false), &target(&bytes, &existing), &registry);
    assert_eq!(found.rows[0].fit, Fit::Known);
    assert_eq!(found.rows[2].fit, Fit::Refused("its checksum storage overlaps the block “sum” that is already set up".into()));
    assert_eq!(setups(&found.blocks()), setups(&blocks[1..2]));
    assert_eq!(plan(&profile(false), &target(&bytes, &blocks), &registry).verdict(), Verdict::Nothing);

    // Another ECU's file: nothing is right where this profile looks. It can
    // still be applied, which is what the extra confirmation is for.
    let other: Vec<u8> = (0..0x50u8).map(|b| b.wrapping_mul(7).wrapping_add(3)).collect();
    let found = plan(&profile(false), &target(&other, &[]), &registry);
    assert_eq!((found.verdict(), found.blocks().len()), (Verdict::NoneCorrect { blocks: 3 }, 3));
    // A file edited since its Original was read: the sums are stale now and right in the Original.
    let mut edited = bytes.clone();
    edited[0x41] ^= 0xFF;
    let found = plan(&profile(false), &Target { untouched: Some(&bytes), ..target(&edited, &[]) }, &registry);
    assert!(found.has_original && found.changed);
    assert!(matches!(found.rows[2].now, Some(Status::Invalid { .. })));
    assert_eq!(found.rows[2].untouched, Some(Status::Verified));
    assert_eq!(found.verdict(), Verdict::AllCorrect { blocks: 3 });
    let found = plan(&profile(false), &Target { untouched: Some(&bytes), ..target(&bytes, &[]) }, &registry);
    assert!(found.has_original && !found.changed && found.rows[0].untouched.is_none());
    // A routine that is not installed cannot be asked: nothing is known.
    let method = Algorithm::Routine { id: "x".into(), params: serde_json::Value::Null };
    let routine = Block::new("r", method, vec![0..4], Storage { offset: 4, order: Order::Big, with_complement: false });
    let unknown = Profile::capture("R", MadeFor::default(), &[routine], &bytes, true);
    let found = plan(&unknown, &target(&bytes, &[]), &registry);
    assert_eq!((found.verdict(), found.blocks().len()), (Verdict::NotChecked { blocks: 1 }, 1));
}

#[test]
fn the_file_round_trips_and_a_damaged_or_newer_one_is_reported_and_left_alone() {
    let dir = Temp::new();
    let path = dir.0.join("sub").join("checksum-profiles.json");
    assert_eq!(Profiles::read(&path).unwrap(), Profiles::default());
    let mut first = profile(true);
    first.made_for = MadeFor { ecu_maker: "Bosch".into(), ecu_model: "ME7.5".into(), file_size: 0x50 };
    let (saved, ()) = Profiles::update(&path, |p| p.add(first.clone())).unwrap();
    Profiles::update(&path, |p| p.add(Profile { name: "Fixed".into(), ..profile(false) })).unwrap();
    assert_eq!(saved.profiles, [first.clone()]);
    assert_eq!(Profiles::read(&path).unwrap().profiles, [first.clone(), Profile { name: "Fixed".into(), ..profile(false) }]);
    assert!(Profiles::update(&path, |p| p.add(first.clone())).unwrap_err().contains("already a profile"));
    let good = std::fs::read_to_string(&path).unwrap();
    assert!(good.contains("\"schemaVersion\": 1") && good.contains("\"base\": 524288"), "{good}");
    for (text, why) in [
        (good[..good.len() / 2].to_string(), "not a file of checksum profiles"),
        ("{\"profiles\":[]}".to_string(), "not a file of checksum profiles"),
        ("{\"schemaVersion\":1,\"profiles\":7}".to_string(), "damaged"),
        ("{\"schemaVersion\":1,\"more\":[]}".to_string(), "damaged"),
        (good.replace("\"multipointTable\"", "\"other\""), "damaged"),
        (good.replace("\"base\":", "\"more\": 1, \"base\":"), "damaged"),
        (good.replace("\"count\": 2", "\"count\": 0"), "is not valid"),
        (good.replace("\"schemaVersion\": 1", "\"schemaVersion\": 2"), "newer version"),
    ] {
        std::fs::write(&path, &text).unwrap();
        let e = Profiles::read(&path).unwrap_err();
        assert!(e.contains(why) && e.contains("left as it is"), "{text}: {e}");
        assert!(Profiles::update(&path, |p| p.remove("ME7")).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "never written over");
    }
    std::fs::File::create(&path).unwrap().set_len(MAX_SMALL_FILE_BYTES + 1).unwrap();
    assert!(Profiles::read(&path).unwrap_err().contains("left as it is"));
}

#[test]
fn names_stay_unique_and_profiles_made_for_this_ecu_are_listed_first() {
    let made = |name: &str, maker: &str, model: &str, size: u64| Profile {
        name: name.into(),
        made_for: MadeFor { ecu_maker: maker.into(), ecu_model: model.into(), file_size: size },
        items: vec![Item::MultipointTable(TableRef { address: size, count: 1, base: 0 })],
    };
    let mut all = Profiles::default();
    for p in [made("A", "Siemens", "MS43", 512 << 10), made("B", "Bosch", "EDC17 C64", 4 << 20), made("C", "", "", 2 << 20)] {
        all.add(p).unwrap();
    }
    all.add(made(" D ", "bosch", "edc17c64", 2 << 20)).unwrap();
    let file = MadeFor { ecu_maker: "Bosch".into(), ecu_model: "EDC17C64".into(), file_size: 2 << 20 };
    let order: Vec<_> = all.ordered_for(&file).into_iter().map(|(p, like)| (p.name.as_str(), like.ecu, like.size)).collect();
    assert_eq!(order, [("D", true, true), ("B", true, false), ("C", false, true), ("A", false, false)]);
    assert_eq!(all.profiles[1].made_for.label(), "Bosch EDC17 C64 · 4 MB file");
    assert_eq!(
        (all.profiles[0].made_for.label(), MadeFor::default().label()),
        ("Siemens MS43 · 512 KB file".into(), "nothing recorded".to_string())
    );

    assert!(all.add(made("A", "", "", 1)).unwrap_err().contains("already a profile"));
    assert!(all.add(Profile { items: Vec::new(), ..made("E", "", "", 1) }).unwrap_err().contains("no blocks"));
    assert!(all.rename("A", "B").unwrap_err().contains("already a profile"));
    assert!(all.rename("A", " ").unwrap_err().contains("needs a name"));
    all.rename("A", " A2 ").unwrap();
    all.rename("A2", "A2").unwrap();
    assert!(all.remove("A").unwrap_err().contains("no longer there"));
    // An import never changes a profile that is there: the same one is skipped
    // whatever it is called, and another of the same name gets a number.
    let same = Profile { name: "Other name".into(), ..all.profiles[1].clone() };
    assert_eq!(all.import(&[same, made("B", "Bosch", "ME7", 1 << 20)]), Imported { added: 1, known: 1, renamed: 1 });
    assert_eq!(all.profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["A2", "B", "C", "D", "B 2"]);
}
