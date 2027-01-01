//! The two migration fixtures of SPEC3 §9, from the files in
//! `tests/fixtures/`.
//!
//! 1. **Recover an existing tune** (`recover-tune/`): import the original BIN,
//!    its modified BIN as a version and the WinOLS CSV; the modified version
//!    exported (there is no checksum correction to turn off yet) has the
//!    modified BIN's SHA-256.
//! 2. **Resolve an all-elements address** (`two-elements.ltproj`, a schema 1
//!    project with a 4,096-byte flash and a 256-byte EEPROM, both from zero,
//!    and `two-elements.csv`): CSV address 4112 is EEPROM offset 0x10, and
//!    editing that one-byte scalar changes only that EEPROM byte.
//!
//! le-core has no all-elements address resolver yet (multi-element projects
//! are R1, ADR-5). [`all_elements`] below states the rule the fixture fixes,
//! the elements one after another in manifest order, so the resolver can be
//! checked against this fixture when it lands.

use std::fs;
use std::path::{Path, PathBuf};

use le_core::project::fsio::sha256_hex;
use le_core::project::{Manifest, Project, VersionProps, changed_ranges};
use le_core::{
    DataMode, Image,
    maps::{MapDef, Origin, Pack},
};

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        use std::time::{SystemTime, UNIX_EPOCH};
        // Tests run on several threads at once: the clock alone can repeat.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = format!(
            "{}-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(format!("lt-fixtures-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        unlock(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The first import is read-only on disk; clear that so the folder can go.
fn unlock(p: &Path) {
    for e in fs::read_dir(p).into_iter().flatten().flatten() {
        if e.file_type().unwrap().is_dir() {
            unlock(&e.path());
        } else {
            let mut perms = fs::metadata(e.path()).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(e.path(), perms);
        }
    }
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &to.join(e.file_name()));
        } else {
            fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

/// An address over all elements, laid one after another in manifest order,
/// as (element index, offset).
fn all_elements(manifest: &Manifest, address: u64) -> Option<(usize, u64)> {
    let mut start = 0u64;
    for (i, e) in manifest.elements.iter().enumerate() {
        if address < start + e.length {
            return Some((i, address - start));
        }
        start += e.length;
    }
    None
}

#[test]
fn fixture_1_recover_an_existing_tune() {
    let t = Temp::new();
    let root = t.0.join("Recover.ltproj");
    let original = fs::read(fixture("recover-tune/original.bin")).unwrap();
    let modified = fs::read(fixture("recover-tune/modified.bin")).unwrap();

    let mut p = Project::create(&root, "Recover", original.clone()).unwrap();
    let first = p.root_version_id().to_string();
    let tuned = p.import_version(&first, 0, modified.clone(), VersionProps::named("Customer tune")).unwrap();
    let element = p.manifest().elements[0].element_id.clone();

    // Reviewed definitions for the paired gateway CSV fixture.
    let mut pack = Pack::new("WinOLS", Origin::Imported);
    let mut boost = MapDef::new("Boost target", &element, 0x1000, 8, 4, DataMode::U16LoHi);
    boost.symbol = "LDRXN".into();
    boost.factor = 0.001;
    pack.maps.push(boost);
    pack.maps.push(MapDef::new("Torque limit", &element, 0x2000, 6, 1, DataMode::U8));
    let target = le_core::ltdef::Target { length: modified.len() as u64, sha256: sha256_hex(&modified), ..Default::default() };
    let text = le_core::ltdef::write(&pack, None, target, None);
    let imported = le_core::ltdef::read(text.as_bytes(), &le_core::ltdef::ElementInfo::of(p.manifest()), Some(&modified)).unwrap().imported;
    assert_eq!(imported.pack.maps.len(), 2);
    let img = Image::new(modified.clone());
    let before = Image::new(original.clone());
    for m in &imported.pack.maps {
        assert_ne!(m.value_at(&img, 0, 0), m.value_at(&before, 0, 0));
    }
    let boost = imported.pack.maps.iter().find(|m| m.symbol == "LDRXN").unwrap();
    assert_eq!((boost.address, boost.columns, boost.rows), (0x1000, 8, 4));
    for m in &imported.pack.maps {
        m.validate(original.len()).unwrap();
    }
    p.save_pack(imported.pack.clone()).unwrap();
    drop(p);

    // Reopen and export the modified version.
    let p = Project::open(&root).unwrap();
    assert_eq!(p.pack_list().count(), 1);
    assert_eq!(p.pack_list().next().unwrap().0.maps, imported.pack.maps);
    let exported = p.version_bytes(&tuned, 0).unwrap();
    assert_eq!(sha256_hex(&exported), sha256_hex(&modified), "the export is the modified BIN, byte for byte");
    assert_eq!(sha256_hex(&p.rebuild_version(&tuned, 0).unwrap()), sha256_hex(&modified), "and so is a rebuild from storage alone");
    assert_eq!(&p.first_import(0).unwrap()[..], &original[..]);
    assert_eq!(p.verify_versions().unwrap(), 2);
}

#[test]
fn fixture_2_resolve_an_all_elements_address() {
    let t = Temp::new();
    let root = t.0.join("two-elements.ltproj");
    copy_dir(&fixture("two-elements.ltproj"), &root);

    let mut p = Project::open(&root).unwrap();
    assert!(p.is_writable());
    assert_eq!(p.element_count(), 2);
    let (flash, eeprom) = (p.working(0).unwrap().to_vec(), p.working(1).unwrap().to_vec());
    assert_eq!((flash.len(), eeprom.len()), (4096, 256));
    assert_eq!(p.manifest().elements[1].name, "EEPROM");
    assert!(p.manifest().elements.iter().all(|e| e.regions[0].start == 0), "both addressed from zero");

    let scalar = MapDef::new("Flag", "all", 0x1010, 1, 1, DataMode::U8);
    assert_eq!((scalar.address, scalar.columns, scalar.rows, scalar.width()), (4112, 1, 1, 1));

    let (i, offset) = all_elements(p.manifest(), scalar.address).unwrap();
    assert_eq!((i, offset), (1, 0x10), "CSV address 4112 is EEPROM offset 0x10");
    assert_eq!(eeprom[0x10], 42, "the value the CSV lists");

    p.write(i, offset, &[0x55]).unwrap();
    p.flush().unwrap();
    let edited = p.save_version(VersionProps::named("Edited")).unwrap();
    drop(p);

    let p = Project::open(&root).unwrap();
    assert_eq!(&p.version_bytes(&edited, 0).unwrap()[..], &flash[..], "the flash is unchanged");
    let new_eeprom = p.version_bytes(&edited, 1).unwrap();
    assert_eq!(changed_ranges(&eeprom, &new_eeprom), vec![0x10..0x11], "only that EEPROM byte changed");
    assert_eq!(new_eeprom[0x10], 0x55);
    assert_eq!(p.verify_versions().unwrap(), 4);
}
