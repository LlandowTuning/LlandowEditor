//! Opening a project whose files are damaged: one file of a freshly created
//! project is replaced by the input, then the project is opened read-only and
//! for writing. Either may refuse; neither may panic (SPEC3 SEC-6).
#![no_main]

use std::path::PathBuf;

use le_core::project::{self, Project};
use libfuzzer_sys::fuzz_target;

/// The files a project reads when it opens.
const FILES: &[&str] = &[
    project::MANIFEST,
    project::IDENTITY,
    project::SUMMARY,
    project::COMMENTS,
    project::BOOKMARKS,
    project::VIEW,
    project::VERSIONS,
    project::PACKS,
    project::JOURNAL,
    project::attachments::ATTACHMENTS,
];

fn scratch() -> PathBuf {
    std::env::temp_dir().join(format!("le-fuzz-{}", std::process::id()))
}

fuzz_target!(|data: &[u8]| {
    let Some((&pick, content)) = data.split_first() else { return };
    let base = scratch();
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let root = base.join("p.ltproj");
    let image: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    let mut fresh = Project::create(&root, "fuzz", image).expect("a fresh project is created");
    // A saved version (so there is a `.ltv`), and a linked file (so there is a list of them).
    let element = fresh.manifest().elements[0].element_id.clone();
    fresh.write(0, 8, &[1, 2, 3]).unwrap();
    let version = fresh.save_version(project::VersionProps::named("v")).unwrap();
    let note = base.join("note.txt");
    std::fs::write(&note, b"note").unwrap();
    fresh.attach_file(None, &note).unwrap();
    drop(fresh);

    // The last pick is the version file.
    let relative = match pick as usize % (FILES.len() + 1) {
        i if i < FILES.len() => FILES[i].to_string(),
        _ => project::blob_file(&version, &element),
    };
    let target = root.join(relative);
    let _ = std::fs::remove_file(&target);
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(&target, content).unwrap();

    if let Ok(p) = Project::open_read_only(&root) {
        // Whatever path the project hands out must lie inside it.
        for a in p.attachments().unwrap_or_default() {
            if let Ok(path) = p.attachment_path(&a) {
                assert!(path.starts_with(root.join("attachments")));
            }
        }
        for v in p.versions().versions.clone() {
            let _ = p.version_bytes(&v.version_id, 0);
        }
    }
    drop(Project::open(&root));
    let _ = std::fs::remove_dir_all(&base);
});
