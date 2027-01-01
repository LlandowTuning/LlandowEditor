//! Version details (SPEC3 UX-12, UX-20, CHK-5): export receipts, linked
//! files, output/torque, comments, and "N maps different from: Original".

use std::fs;
use std::path::{Path, PathBuf};

use le_core::DataMode;
use le_core::maps::{MapDef, Origin, Pack};
use le_core::project::attachments::{ATTACHMENTS, read_attachments, safe_file_name};
use le_core::project::receipts::{CHECKSUMS_NOT_CHECKED, ExportDone, RECEIPTS};
use le_core::project::versions::{VERSION_DETAILS, VersionExtras, map_touches};
use le_core::project::{Error, Project, VersionProps, changed_ranges};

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
        let dir = std::env::temp_dir().join(format!("lt-version-details-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
    fn project(&self) -> PathBuf {
        self.0.join("Golf.ltproj")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        // The first import is read-only on disk.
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
        unlock(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

const LEN: usize = 16 * 1024;

fn project(t: &Temp) -> Project {
    Project::create(&t.project(), "Golf", le_core::synthetic_image(LEN, 7)).unwrap()
}

fn element(p: &Project) -> String {
    p.manifest().elements[0].element_id.clone()
}

#[test]
fn an_export_is_recorded_with_its_version_hashes_and_unchecked_checksums() {
    let t = Temp::new();
    let mut p = project(&t);
    assert!(p.receipts().unwrap().is_empty(), "no file until the first export");

    // Export the first import unchanged.
    let image = p.working(0).unwrap().to_vec();
    let out = t.0.join("out.bin");
    fs::write(&out, &image).unwrap();
    let r = p
        .record_export(ExportDone {
            file: &out,
            format: "Binary",
            base_address: 0,
            element: 0,
            image: &image,
            confirmed: true,
            user: "alice",
            checksum_methods: &[],
        })
        .unwrap();
    let root = p.root_version_id().to_string();
    assert_eq!(r.version_id, root);
    assert_eq!(r.version_sha256, p.manifest().elements[0].sha256);
    assert_eq!(r.image_sha256, r.version_sha256);
    assert_eq!(r.file_sha256, r.image_sha256, "a binary file is the image");
    assert!(!r.unsaved_edits);
    assert_eq!(r.checksums, CHECKSUMS_NOT_CHECKED);
    assert!(r.confirmed);

    // Then edit, and export as HEX at an address: the edits are noted.
    p.write(0, 0x20, &[0xAA]).unwrap();
    let image = p.working(0).unwrap().to_vec();
    let hex = t.0.join("out.hex");
    fs::write(&hex, b":00000001FF\n").unwrap();
    let r2 = p
        .record_export(ExportDone {
            file: &hex,
            format: "Intel HEX",
            base_address: 0x80000,
            element: 0,
            image: &image,
            confirmed: true,
            user: "",
            checksum_methods: &[],
        })
        .unwrap();
    assert!(r2.unsaved_edits);
    assert_eq!(r2.base_address, 0x80000);
    assert_ne!(r2.image_sha256, r2.version_sha256);
    assert_ne!(r2.file_sha256, r2.image_sha256);

    // Kept on disk, in order, and read again after reopening.
    p.flush().unwrap();
    drop(p);
    assert!(t.project().join(RECEIPTS).is_file());
    let p = Project::open(&t.project()).unwrap();
    let all = p.receipts().unwrap();
    assert_eq!(all, vec![r, r2]);
}

#[test]
fn receipts_are_not_written_to_a_read_only_project_or_over_an_outside_change() {
    let t = Temp::new();
    let mut p = project(&t);
    let image = p.working(0).unwrap().to_vec();
    let out = t.0.join("o.bin");
    fs::write(&out, &image).unwrap();
    let done = || ExportDone {
        file: &out,
        format: "Binary",
        base_address: 0,
        element: 0,
        image: &image,
        confirmed: true,
        user: "",
        checksum_methods: &[],
    };
    p.record_export(done()).unwrap();

    let ro = Project::open_read_only(&t.project()).unwrap();
    assert_eq!(ro.receipts().unwrap().len(), 1, "a read-only project can still list them");
    drop(ro);

    // Something else rewrites the file: the next write is refused.
    fs::write(t.project().join(RECEIPTS), b"{\"schemaVersion\":1,\"receipts\":[]}\n").unwrap();
    assert!(matches!(p.record_export(done()), Err(Error::ExternalChange(_))));
}

#[test]
fn linked_files_are_copied_listed_opened_and_removed() {
    let t = Temp::new();
    let mut p = project(&t);
    let v = p.import_version(&p.root_version_id().to_string(), 0, vec![1; LEN], VersionProps::named("Stage 1")).unwrap();

    let log = t.0.join("dyno run: 1.csv");
    fs::write(&log, b"rpm,torque\n2000,300\n").unwrap();
    let a = p.attach_file(Some(&v), &log).unwrap();
    assert_eq!(a.file_name, "dyno run_ 1.csv", "a character Windows refuses is replaced");
    assert_eq!(a.version_id.as_deref(), Some(v.as_str()));
    assert_eq!(a.length, 20);
    let copy = p.attachment_path(&a).unwrap();
    assert_eq!(fs::read(&copy).unwrap(), fs::read(&log).unwrap());
    assert!(copy.starts_with(t.project()));

    // A project-level file too, and an unknown version is refused.
    let notes = t.0.join("notes.txt");
    fs::write(&notes, b"customer wants 2 bar").unwrap();
    let b = p.attach_file(None, &notes).unwrap();
    assert!(matches!(p.attach_file(Some("nope"), &notes), Err(Error::UnknownVersion(_))));
    assert_eq!(p.attachments().unwrap(), vec![a.clone(), b.clone()]);

    // The browser reads the list without opening the project.
    assert_eq!(read_attachments(&t.project()), vec![a.clone(), b.clone()]);
    assert!(t.project().join(ATTACHMENTS).is_file());

    // Removing deletes only the project's copy.
    p.remove_attachment(&a.attachment_id).unwrap();
    assert!(!copy.exists());
    assert!(!copy.parent().unwrap().exists());
    assert!(log.exists(), "the original file is untouched");
    assert_eq!(p.attachments().unwrap(), vec![b.clone()]);
    assert!(p.remove_attachment(&a.attachment_id).is_err());

    // A read-only project refuses.
    drop(p);
    let mut ro = Project::open_read_only(&t.project()).unwrap();
    assert!(matches!(ro.attach_file(None, &notes), Err(Error::ReadOnly(_))));
    assert!(matches!(ro.remove_attachment(&b.attachment_id), Err(Error::ReadOnly(_))));
}

#[test]
fn version_details_that_cannot_be_read_are_an_error_and_not_none() {
    let t = Temp::new();
    let mut p = project(&t);
    let root = p.root_version_id().to_string();
    assert_eq!(p.try_version_extras(&root).unwrap(), VersionExtras::default(), "no file yet");
    let extras = VersionExtras { output_ps: "180".into(), ..Default::default() };
    p.set_version_extras(&root, extras.clone()).unwrap();
    assert_eq!(p.try_version_extras(&root).unwrap(), extras);

    let file = t.project().join(VERSION_DETAILS);
    fs::write(&file, b"not details").unwrap();
    assert!(matches!(p.try_version_extras(&root), Err(Error::Invalid { .. })));
    assert!(p.version_extras(&root).is_empty(), "the old method still gives the default");
}

#[test]
fn an_export_that_cannot_be_read_back_is_an_error_and_leaves_no_record() {
    let t = Temp::new();
    let mut p = project(&t);
    let image = p.working(0).unwrap().to_vec();
    // Not there at all, and there but not a file that can be read.
    for file in [t.0.join("gone.bin"), t.0.clone()] {
        let done = ExportDone {
            file: &file,
            format: "Binary",
            base_address: 0,
            element: 0,
            image: &image,
            confirmed: true,
            user: "t",
            checksum_methods: &[],
        };
        let e = p.record_export(done).expect_err("no receipt without the file's hash");
        assert!(matches!(&e, Error::Invalid { path, .. } if path == &file), "{e}");
        assert!(e.to_string().contains("could not be read back"), "{e}");
    }
    assert!(p.receipts().unwrap().is_empty());
}

#[test]
fn safe_names() {
    assert_eq!(safe_file_name("a/b\\c?.txt"), "a_b_c_.txt");
    assert_eq!(safe_file_name("  "), "attachment");
    assert_eq!(safe_file_name(".."), "attachment");
    let long = format!("{}.log", "x".repeat(200));
    let s = safe_file_name(&long);
    assert!(s.ends_with(".log") && s.chars().count() <= 120, "{s}");
}

#[test]
fn output_torque_and_comments_are_kept_per_version_and_for_the_project() {
    let t = Temp::new();
    let mut p = project(&t);
    let root = p.root_version_id().to_string();
    let v = p.import_version(&root, 0, vec![2; LEN], VersionProps::named("Stage 1")).unwrap();
    assert!(p.version_extras(&v).is_empty());
    let extras = VersionExtras { output_ps: " 180 ".into(), output_kw: "132".into(), torque_nm: "380".into() };
    p.set_version_extras(&v, extras).unwrap();
    assert_eq!(p.version_extras(&v).output_ps, "180");
    assert_eq!(p.version_extras(&v).text(), "180 PS / 132 kW · 380 Nm");
    assert!(p.version_extras(&root).is_empty());
    assert!(matches!(p.set_version_extras("nope", VersionExtras::default()), Err(Error::UnknownVersion(_))));

    let c1 = p.add_comment(Some(&v), "alice", "Logged on the road: smooth").unwrap();
    let c2 = p.add_comment(None, "", "Customer collects Friday").unwrap();
    assert!(p.add_comment(None, "", "   ").is_err());
    assert!(matches!(p.add_comment(Some("nope"), "", "x"), Err(Error::UnknownVersion(_))));
    p.flush().unwrap();
    drop(p);

    let mut p = Project::open(&t.project()).unwrap();
    let cs = p.comments().unwrap();
    assert_eq!(cs.len(), 2);
    assert_eq!((cs[0].comment_id.as_str(), cs[0].version_id.as_deref(), cs[0].author.as_str()), (c1.as_str(), Some(v.as_str()), "alice"));
    assert_eq!((cs[1].comment_id.as_str(), cs[1].version_id.as_deref()), (c2.as_str(), None));
    assert_eq!(p.version_extras(&v).torque_nm, "380");
    p.remove_comment(&c1).unwrap();
    assert_eq!(p.comments().unwrap().len(), 1);

    // Clearing the values removes the entry.
    p.set_version_extras(&v, VersionExtras::default()).unwrap();
    assert!(p.version_details().unwrap().versions.is_empty());
    assert!(t.project().join(VERSION_DETAILS).is_file());
}

#[test]
fn a_file_from_a_newer_build_is_not_overwritten() {
    let t = Temp::new();
    let mut p = project(&t);
    fs::write(t.project().join(VERSION_DETAILS), b"{\"schemaVersion\":99}\n").unwrap();
    assert!(matches!(p.comments(), Err(Error::NewerSchema { .. })));
    assert!(matches!(p.add_comment(None, "", "x"), Err(Error::NewerSchema { .. })));
    assert_eq!(fs::read(t.project().join(VERSION_DETAILS)).unwrap(), b"{\"schemaVersion\":99}\n");
}

#[test]
fn maps_different_counts_the_enabled_packs_maps_that_changed() {
    let t = Temp::new();
    let mut p = project(&t);
    let e = element(&p);
    let root = p.root_version_id().to_string();

    let mut pack = Pack::new("Stage maps", Origin::User);
    let mut ign = MapDef::new("Ignition", &e, 0x1000, 4, 4, DataMode::U16HiLo); // 0x1000..0x1020
    ign.map_id = "ign".into();
    let mut boost = MapDef::new("Boost", &e, 0x2000, 8, 1, DataMode::U8); // 0x2000..0x2008
    boost.map_id = "boost".into();
    let mut limit = MapDef::new("Limit", &e, 0x3000, 1, 1, DataMode::U16HiLo); // 0x3000..0x3002
    limit.map_id = "limit".into();
    pack.maps = vec![ign, boost, limit];
    p.save_pack(pack.clone()).unwrap();

    let mut other = Pack::new("Disabled pack", Origin::User);
    let mut hidden = MapDef::new("Hidden", &e, 0x1000, 1, 1, DataMode::U8);
    hidden.map_id = "hidden".into();
    other.maps = vec![hidden];
    p.save_pack(other.clone()).unwrap();
    p.set_pack_enabled(&other.pack_id, false).unwrap();

    // Change the last byte of Ignition, a byte just past Boost, and the
    // first byte of Limit.
    let mut bytes = p.version_bytes(&root, 0).unwrap().to_vec();
    bytes[0x101F] ^= 0xFF;
    bytes[0x2008] ^= 0xFF;
    bytes[0x3000] ^= 0xFF;
    let v = p.import_version(&root, 0, bytes.clone(), VersionProps::named("Stage 1")).unwrap();

    let names: Vec<String> = p.maps_different(&v, 0).unwrap().into_iter().map(|m| m.name).collect();
    assert_eq!(names, ["Ignition", "Limit"]);
    assert!(p.maps_different(&root, 0).unwrap().is_empty(), "the Original against itself");

    // Enabling the other pack counts its map too.
    p.set_pack_enabled(&other.pack_id, true).unwrap();
    assert_eq!(p.maps_different(&v, 0).unwrap().len(), 2, "Hidden is 0x1000 only, unchanged");
    bytes[0x1000] ^= 1;
    let v2 = p.import_version(&root, 0, bytes, VersionProps::named("Stage 2")).unwrap();
    let names: Vec<String> = p.maps_different(&v2, 0).unwrap().into_iter().map(|m| m.name).collect();
    assert_eq!(names, ["Ignition", "Limit", "Hidden"]);
    // Between two versions: only the byte at 0x1000 differs.
    let names: Vec<String> = p.maps_different_between(&v, &v2, 0).unwrap().into_iter().map(|m| m.name).collect();
    assert_eq!(names, ["Ignition", "Hidden"]);
}

#[test]
fn map_touches_uses_the_sorted_ranges() {
    let a = vec![0u8; 64];
    let mut b = a.clone();
    b[10] = 1;
    b[40] = 1;
    let ranges = changed_ranges(&a, &b);
    let at = |addr: u64, cols: u32| MapDef::new("m", "e", addr, cols, 1, DataMode::U8);
    assert!(map_touches(&at(10, 1), &ranges));
    assert!(map_touches(&at(5, 6), &ranges), "5..11 holds 10");
    assert!(!map_touches(&at(5, 5), &ranges), "5..10 stops before it");
    assert!(!map_touches(&at(11, 29), &ranges), "11..40 sits between");
    assert!(map_touches(&at(11, 30), &ranges));
    assert!(!map_touches(&at(41, 4), &ranges));
    assert!(!map_touches(&at(10, 1), &[]));
}
