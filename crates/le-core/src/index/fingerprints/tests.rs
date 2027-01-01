use super::*;
use crate::index::{Index, keys};
use crate::project::fsio::sha256_hex;
use crate::project::{MANIFEST, VersionProps};
use std::fs;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("lt-prints-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Bytes that look like nothing in particular, the same on every run.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

fn made_up(rel_path: &str, seed: u64) -> ProjectPrints {
    let image = noise(600, seed);
    let print = ImagePrint { version_id: format!("v{seed}"), element_id: "flash".into(), ..ImagePrint::of(&image) };
    ProjectPrints { rel_path: rel_path.into(), stamp: Some(Stamp { len: seed, secs: 5, nanos: 6 }), images: vec![print], problems: vec![] }
}

#[test]
fn a_cache_of_another_number_root_or_shape_is_made_again_and_never_misread() {
    let dir = Temp::new();
    let root = Path::new("a-library-that-is-not-there");
    let file = file_beside(&dir.0.join("0123abcd.json"));
    assert_eq!(file.file_name().unwrap(), "0123abcd.fingerprints.json");
    let mut prints = Fingerprints::empty(root);
    prints.put(made_up("b.ltproj", 2));
    prints.put(made_up("a.ltproj", 1));
    prints.save(&file).unwrap();
    let loaded = Fingerprints::load(&file, root).expect("its own file reads");
    assert_eq!(loaded, prints);
    assert_eq!(loaded.projects().iter().map(|p| p.rel_path.as_str()).collect::<Vec<_>>(), ["a.ltproj", "b.ltproj"]);
    assert_eq!(loaded.image_count(), 2);

    assert!(Fingerprints::load(&file, Path::new("another-root")).is_none());
    let text = String::from_utf8(fs::read(&file).unwrap()).unwrap();
    let number = format!("\"schemaVersion\":{FINGERPRINT_SCHEMA}");
    assert!(text.contains(&number));
    for other in [0, FINGERPRINT_SCHEMA + 1] {
        fs::write(&file, text.replace(&number, &format!("\"schemaVersion\":{other}"))).unwrap();
        assert!(Fingerprints::load(&file, root).is_none(), "format number {other}");
    }
    for damaged in [&text[..text.len() / 2], "[]", ""] {
        fs::write(&file, damaged).unwrap();
        assert!(Fingerprints::load(&file, root).is_none());
    }
    fs::remove_file(&file).unwrap();
    assert!(Fingerprints::load(&file, root).is_none());

    // A record with something of the wrong shape goes whole; its neighbour stays.
    let spoil: [fn(&mut ProjectPrints); 5] = [
        |p| p.rel_path = "../a.ltproj".into(),
        |p| p.images[0].sha256 = "ABC".into(),
        |p| p.images[0].version_id = "a/b".into(),
        |p| p.images[0].sketches[0].data.truncate(sketch::BYTES - 1),
        |p| p.images[0].element_id.clear(),
    ];
    for change in spoil {
        let mut bad = prints.clone();
        change(&mut bad.projects[0]);
        bad.save(&file).unwrap();
        let kept = Fingerprints::load(&file, root).unwrap();
        assert_eq!(kept.projects(), &prints.projects()[1..]);
    }
    // An image without this build's sketch is kept but counts as unread.
    let mut bare = prints.clone();
    bare.projects[0].images[0].sketches.clear();
    bare.save(&file).unwrap();
    assert!(!Fingerprints::load(&file, root).unwrap().projects()[0].images[0].is_complete());
}

#[test]
fn a_pass_reads_each_image_once_and_goes_on_where_it_stopped() {
    let dir = Temp::new();
    let root = dir.0.join("projects");
    let stock = noise(4096, 1);
    let mut a = Project::create(&root.join("a.ltproj"), "A", stock.clone()).unwrap();
    let base = a.root_version_id().to_string();
    let element = a.manifest().elements[0].element_id.clone();
    let mut tuned = stock.clone();
    tuned[100] ^= 1;
    a.import_version(&base, 0, tuned, VersionProps::named("Stage 1")).unwrap();
    drop(Project::create(&root.join("b.ltproj"), "B", noise(4096, 2)).unwrap());
    let mut index = Index::empty(&root);
    index.refresh(&root);
    let file = dir.0.join("cache.fingerprints.json");

    // The first pass is stopped after one project.
    let mut prints = Fingerprints::empty(&root);
    assert!(index.entries.iter().all(|e| prints.needs_reading(e)));
    let first = read_project(&root, &index.entries[0], None);
    assert_eq!((first.images_read, first.record.images.len(), first.record.problems.len()), (2, 2, 0));
    prints.put(first.record);
    prints.save(&file).unwrap();

    // The next one takes up the saved cache and reads only what is left.
    let mut prints = Fingerprints::load(&file, &root).unwrap();
    let left: Vec<&Entry> = index.entries.iter().filter(|e| prints.needs_reading(e)).collect();
    assert_eq!(left.iter().map(|e| e.rel_path.as_str()).collect::<Vec<_>>(), ["b.ltproj"]);
    let second = read_project(&root, left[0], None);
    assert_eq!(second.images_read, 1);
    prints.put(second.record);
    assert!(!index.entries.iter().any(|e| prints.needs_reading(e)));
    let held = prints.project("a.ltproj").unwrap().clone();
    let original = held.image(&base, &element).unwrap();
    assert_eq!((original.sha256.as_str(), original.length), (sha256_hex(&stock).as_str(), 4096));
    assert_eq!(original.sketches, sketches_of(&stock));
    assert_eq!(prints.holders(&original.sha256, 4096).len(), 1);

    // A changed property gives the summary a new stamp. Nothing is read again.
    a.set_property(keys::MAKE, "Made up").unwrap();
    index.refresh(&root);
    assert!(prints.needs_reading(&index.entries[0]) && !prints.needs_reading(&index.entries[1]));
    let again = read_project(&root, &index.entries[0], prints.project("a.ltproj"));
    assert_eq!((again.images_read, &again.record.images), (0, &held.images));
    prints.put(again.record);
    assert!(!prints.needs_reading(&index.entries[0]));

    // Of a project with one more version, only that version is read.
    let mut more = stock.clone();
    more[7] ^= 0x80;
    let added = a.import_version(&base, 0, more.clone(), VersionProps::named("Stage 2")).unwrap();
    index.refresh(&root);
    let grown = read_project(&root, &index.entries[0], prints.project("a.ltproj"));
    assert_eq!((grown.images_read, grown.record.images.len()), (1, 3));
    assert_eq!(grown.record.image(&added, &element).unwrap().sha256, sha256_hex(&more));
    prints.put(grown.record);

    // A project this program changed is looked at again whatever its stamp says.
    assert!(prints.forget_stamp("a.ltproj") && !prints.forget_stamp("a.ltproj") && !prints.forget_stamp("c.ltproj"));
    assert!(prints.needs_reading(&index.entries[0]));
    assert_eq!(read_project(&root, &index.entries[0], prints.project("a.ltproj")).images_read, 0);

    // A project that does not open is noted and tried again; what was known of it stays.
    fs::write(root.join("b.ltproj").join(MANIFEST), b"{").unwrap();
    let broken = read_project(&root, &index.entries[1], None);
    assert_eq!((broken.images_read, broken.record.images.len(), broken.record.problems.len()), (0, 0, 1));
    let kept = read_project(&root, &index.entries[1], prints.project("b.ltproj"));
    assert_eq!((kept.record.images.len(), kept.record.problems.len()), (1, 0));
    prints.put(broken.record);
    assert!(prints.needs_reading(&index.entries[1]));
    assert_eq!(prints.retain(|p| p.rel_path != "b.ltproj"), 1);
    assert!(prints.project("b.ltproj").is_none());
}

#[test]
fn ten_thousand_projects_answer_which_images_are_alike_without_a_file_being_read() {
    // No folder of this root exists, and `similar` is given no path: the
    // answer can only come from the records.
    let root = Path::new("a-library-that-is-not-there");
    let length = 4u64 << 20;
    let base = noise(sketch::BYTES, 99);
    let reference =
        ImagePrint { sketches: vec![Sketch { kind: sketch::SAME_OFFSET, data: base.clone() }], length, ..ImagePrint::of(b"reference") };
    // Version 1 of every thousandth project is the reference with a few
    // changed blocks: one in project 0, two in project 1000 and so on.
    let near = |changed: usize| {
        let mut data = base.clone();
        for block in 0..changed {
            data[2 * (3 * block + 1)] ^= 0x55;
        }
        data
    };
    let mut prints = Fingerprints::empty(root);
    for p in 0..10_000usize {
        let images = (0..4usize)
            .map(|v| {
                let n = (4 * p + v) as u64;
                let (sha256, data) = match (p, v) {
                    (5_000, 0) => (reference.sha256.clone(), base.clone()),
                    (_, 1) if p % 1_000 == 0 => (format!("{n:064x}"), near(p / 1_000 + 1)),
                    _ => (format!("{n:064x}"), noise(sketch::BYTES, n + 1_000)),
                };
                let sketches = vec![Sketch { kind: sketch::SAME_OFFSET, data }];
                ImagePrint { version_id: format!("v{v}"), element_id: "flash".into(), sha256, length, sketches }
            })
            .collect();
        let stamp = Some(Stamp { len: 900, secs: 1_800_000_000, nanos: 0 });
        prints.put(ProjectPrints { rel_path: format!("P{p:05}.ltproj"), stamp, images, problems: vec![] });
    }
    assert_eq!(prints.image_count(), 40_000);

    let start = std::time::Instant::now();
    let found = similar(&reference, 0..length, prints.projects());
    let took = start.elapsed();
    assert_eq!(found.len(), 40_000);
    assert!(found[0].identical && found[0].project.rel_path == "P05000.ltproj" && found[0].image.version_id == "v0");
    assert!(!found[1].identical);
    let nearest: Vec<&str> = found[1..11].iter().map(|c| c.project.rel_path.as_str()).collect();
    let planted: Vec<String> = (0..10).map(|k| format!("P{:05}.ltproj", 1_000 * k)).collect();
    assert_eq!(nearest, planted);
    assert!(found[1..11].iter().all(|c| c.image.version_id == "v1"));
    assert!(found[10].estimate > found[11].estimate && found[11].estimate.is_some());
    assert_eq!(prints.holders(&reference.sha256, length).len(), 1);
    // An image the range reaches past is left out, as the comparison leaves it out.
    assert_eq!(similar(&reference, 0..length + 1, prints.projects()).len(), 0);

    let file = prints.encode().unwrap();
    println!("40,000 saved images: ranked in {took:.2?}; the cache file is {} bytes, {} for each image", file.len(), file.len() / 40_000);
}
