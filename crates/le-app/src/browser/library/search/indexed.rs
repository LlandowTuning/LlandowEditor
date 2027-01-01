//! Duplicates and similar images, answered from the library's fingerprints
//! (`le_core::index::fingerprints`) instead of by opening every project.
//!
//! - Which images are the same is known from their recorded SHA-256 alone.
//! - Which are alike is first put in order from the sketches, without reading
//!   a file. Only the closest are then read and compared byte by byte, and
//!   that figure is the one shown: a sketch never is.
//! - A project the fingerprints do not cover yet is read as before when there
//!   are few of them, and left out and counted when there are many.
//! - A project whose list entry and fingerprints do not fit together is read
//!   as before, so a row never rests on a guess.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use le_core::index::Entry;
use le_core::index::fingerprints::{self, ImagePrint, ProjectPrints};
use le_core::index::sketch;
use le_core::project::{Project, Summary};

use super::{Filter, Hit, Progress, Results, View, check, scan};

/// Up to this many projects without fingerprints are read there and then.
/// More than that are left out, and the window says so.
const READ_NOW: usize = 16;

/// The closest images that are always compared byte by byte.
const COMPARED: usize = 64;

/// The most that are compared, however many look close.
const MOST_COMPARED: usize = 512;

/// A project the fingerprints answer for.
struct Known<'a> {
    path: &'a Path,
    summary: &'a Summary,
    record: &'a ProjectPrints,
}

/// A saved image picked for the real comparison.
struct Chosen {
    path: PathBuf,
    version_id: String,
    element_id: String,
}

pub(super) fn search(paths: &[PathBuf], filter: &Filter, view: &View, progress: &Progress, found: &mut Results) -> Result<(), String> {
    let mut read: Vec<PathBuf> = Vec::new();
    let mut waiting: Vec<PathBuf> = Vec::new();
    let mut chosen: Vec<Chosen> = Vec::new();
    {
        // Held while the candidates are picked, never while a file is read.
        let prints = view.prints.lock().unwrap();
        let changed = view.changed.lock().unwrap().clone();
        let mut known: Vec<Known<'_>> = Vec::new();
        for path in paths {
            let Some((entry, summary)) = entry_of(view, path).and_then(|e| Some((e, e.summary.as_ref()?))) else {
                read.push(path.clone());
                continue;
            };
            match prints.current(entry).filter(|_| !changed.contains(&entry.rel_path)) {
                None => waiting.push(path.clone()),
                Some(record) if fits(summary, record) => known.push(Known { path, summary, record }),
                Some(_) => read.push(path.clone()),
            }
        }
        progress.step(0)?;
        for k in &known {
            found.errors.extend(k.record.problems.iter().map(|problem| format!("{} · {problem}", k.path.display())));
        }
        match filter {
            Filter::Similar { bytes, range, reference } => {
                let own = ImagePrint::of(bytes);
                let by_record: HashMap<&str, &Known<'_>> = known.iter().map(|k| (k.record.rel_path.as_str(), k)).collect();
                let full = sketch::FULL * range.len() as u64;
                let (mut left_out, mut unranked) = (0usize, 0usize);
                for c in fingerprints::similar(&own, range.start as u64..range.end as u64, known.iter().map(|k| k.record)) {
                    let k = by_record[c.project.rel_path.as_str()];
                    let element = k.summary.elements.iter().position(|e| e.element_id == c.image.element_id);
                    if k.path == reference.0 && c.image.version_id == reference.1 && element == Some(reference.2) {
                        continue;
                    }
                    if c.identical {
                        found.hits.extend(row(k, c.image, "Identical image".into(), true, 1.));
                        continue;
                    }
                    // Past the first few, only images whose sketch says that
                    // at least half the range is the same are worth reading.
                    let close = c.estimate.is_some_and(|estimate| 2 * estimate >= full);
                    if chosen.len() < COMPARED || (close && chosen.len() < MOST_COMPARED) {
                        chosen.push(Chosen {
                            path: k.path.to_owned(),
                            version_id: c.image.version_id.clone(),
                            element_id: c.image.element_id.clone(),
                        });
                    } else if c.estimate.is_some() {
                        left_out += 1;
                    } else {
                        unranked += 1;
                    }
                }
                if left_out + unranked > 0 {
                    let mut note = format!(
                        "The {} closest of {} other saved images were compared byte by byte. The rest are less alike by their fingerprints and are not listed.",
                        chosen.len(),
                        chosen.len() + left_out + unranked
                    );
                    if unranked > 0 {
                        note.push_str(&format!(" {unranked} of them differ too much in size from the reference to be ranked."));
                    }
                    found.note = Some(note);
                }
            }
            _ => {
                for k in &known {
                    for element in &k.summary.elements {
                        for version in &k.summary.versions {
                            if let Some(image) = k.record.image(&version.version_id, &element.element_id) {
                                found.hits.extend(row(k, image, String::new(), false, 0.));
                            }
                        }
                    }
                }
            }
        }
    }
    if waiting.len() <= READ_NOW {
        read.append(&mut waiting);
    }
    found.waiting = waiting.len();

    // What is left needs files: the chosen images, one project at a time, and
    // the projects that are read whole.
    let mut projects: Vec<(PathBuf, Vec<Chosen>)> = Vec::new();
    let mut place = HashMap::<PathBuf, usize>::new();
    for image in chosen {
        let at = *place.entry(image.path.clone()).or_insert_with(|| {
            projects.push((image.path.clone(), Vec::new()));
            projects.len() - 1
        });
        projects[at].1.push(image);
    }
    let answered = paths.len().saturating_sub(projects.len() + read.len());
    let mut remaining = 65_536usize;
    for (i, (path, images)) in projects.iter().enumerate() {
        progress.step(answered + i)?;
        let p = match Project::open_read_only(path) {
            Ok(p) => p,
            Err(e) => {
                found.errors.push(format!("{} · {e}", path.display()));
                continue;
            }
        };
        for image in images {
            progress.step(answered + i)?;
            let version = p.versions().versions.iter().find(|v| v.version_id == image.version_id);
            let element = p.manifest().elements.iter().position(|e| e.element_id == image.element_id);
            match version.zip(element) {
                Some((v, index)) => found.hits.extend(check(filter, &p, path, v, index, &mut remaining, &mut found.errors)),
                None => found.errors.push(format!("{} · a saved version has changed. Search again.", path.display())),
            }
        }
    }
    scan(&read, filter, progress, answered + projects.len(), found)
}

/// The list entry of a project folder under the view's root.
fn entry_of<'a>(view: &'a View, path: &Path) -> Option<&'a Entry> {
    let rel = path.strip_prefix(&view.root).ok()?;
    let rel = rel.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
    let at = view.index.entries.binary_search_by(|e| e.rel_path.as_str().cmp(&rel)).ok()?;
    Some(&view.index.entries[at])
}

/// The summary names every version and memory the record has an image of, and
/// nothing is missing that the record does not account for.
fn fits(summary: &Summary, record: &ProjectPrints) -> bool {
    summary.versions.len() == summary.version_count
        && record.images.iter().all(|image| {
            summary.versions.iter().any(|v| v.version_id == image.version_id)
                && summary.elements.iter().any(|e| e.element_id == image.element_id)
        })
        && (!record.problems.is_empty() || record.images.len() == summary.versions.len() * summary.elements.len())
}

/// The result row of a saved image, from the list entry and the record alone.
fn row(k: &Known<'_>, image: &ImagePrint, reason: String, exact: bool, score: f64) -> Option<Hit> {
    let version = k.summary.versions.iter().find(|v| v.version_id == image.version_id)?;
    let element_index = k.summary.elements.iter().position(|e| e.element_id == image.element_id)?;
    Some(Hit {
        targets: None,
        path: k.path.to_owned(),
        project_id: k.summary.project_id.clone(),
        project: k.summary.name.clone(),
        version_id: image.version_id.clone(),
        version: version.name.clone(),
        element_id: image.element_id.clone(),
        hash: image.sha256.clone(),
        element_name: k.summary.elements[element_index].name.clone(),
        element_index,
        multiple: k.summary.elements.len() > 1,
        size: usize::try_from(image.length).ok()?,
        reason,
        selected: false,
        original: k.summary.original_version_id == image.version_id,
        exact,
        score,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{Mode, Query, search};
    use super::*;
    use crate::services::extensions::tests::TempDir;
    use le_core::index::Index;
    use le_core::index::fingerprints::Fingerprints;
    use le_core::project::VersionProps;
    use std::sync::{Arc, Mutex};

    /// Every row as the window would show and act on it.
    fn rows(found: &Results) -> Vec<String> {
        let row = |h: &Hit| {
            format!(
                "{} {} {} | {} {} | {} {} {} {} | {} {} | {} {} {} | {:016x}",
                h.path.display(),
                h.project_id,
                h.project,
                h.version_id,
                h.version,
                h.element_id,
                h.element_name,
                h.element_index,
                h.multiple,
                h.hash,
                h.size,
                h.reason,
                h.original,
                h.exact,
                h.score.to_bits()
            )
        };
        found.hits.iter().map(row).collect()
    }

    #[test]
    fn the_fingerprints_answer_as_the_files_do_and_duplicates_without_reading_one() {
        let dir = TempDir::new("library-fingerprints");
        let root = dir.0.join("projects");
        let stock: Vec<u8> = (0..4096u32).map(|i| (i * 7 + i / 64) as u8).collect();
        let tuned = |changes: usize| {
            let mut image = stock.clone();
            for i in 0..changes {
                image[i * 37 % 4096] ^= 0xA5;
            }
            image
        };
        // A and B start from the same file; D is a copy of A's first stage; C is something else.
        let mut a = Project::create(&root.join("a.ltproj"), "A", stock.clone()).unwrap();
        let base = a.root_version_id().to_string();
        a.import_version(&base, 0, tuned(10), VersionProps::named("Stage 1")).unwrap();
        drop(a);
        let mut b = Project::create(&root.join("sub").join("b.ltproj"), "B", stock.clone()).unwrap();
        let base = b.root_version_id().to_string();
        b.import_version(&base, 0, tuned(300), VersionProps::named("Stage 2")).unwrap();
        drop(b);
        drop(Project::create(&root.join("c.ltproj"), "C", vec![9; 4096]).unwrap());
        drop(Project::create(&root.join("d.ltproj"), "D", tuned(10)).unwrap());

        let mut index = Index::empty(&root);
        index.refresh(&root);
        let mut prints = Fingerprints::empty(&root);
        for entry in &index.entries {
            prints.put(fingerprints::read_project(&root, entry, None).record);
        }
        let paths: Vec<PathBuf> = index.entries.iter().map(|e| index.path_of(&root, e)).collect();
        assert_eq!(paths.len(), 4);
        let view = View { root: root.clone(), index: Arc::new(index), prints: Arc::new(Mutex::new(prints)), changed: Default::default() };
        let run = |mode, view: Option<&View>| {
            let reference = Some((paths[0].clone(), None));
            search(paths.clone(), Query { mode, ..Default::default() }, reference, view.cloned(), &Default::default()).unwrap()
        };

        let from_files = [run(Mode::Duplicates, None), run(Mode::Similar, None)];
        assert_eq!((from_files[0].hits.len(), from_files[1].hits.len()), (4, 5));
        for (mode, files) in [Mode::Duplicates, Mode::Similar].into_iter().zip(&from_files) {
            let found = run(mode, Some(&view));
            assert_eq!(rows(&found), rows(files));
            assert!(found.errors.is_empty() && found.waiting == 0 && found.note.is_none());
        }

        // A project this program has just changed is read again, not taken on trust.
        view.changed.lock().unwrap().insert("a.ltproj".into());
        let mut reread = rows(&run(Mode::Duplicates, Some(&view)));
        let mut expected = rows(&from_files[0]);
        reread.sort();
        expected.sort();
        assert_eq!(reread, expected);
        view.changed.lock().unwrap().clear();

        // With the projects gone from the disk, the duplicates are still
        // answered, which the files could not do: no file was read for them.
        fs_gone(&root, &dir.0.join("moved"));
        let found = run(Mode::Duplicates, Some(&view));
        assert_eq!(rows(&found), rows(&from_files[0]));
        assert!(found.errors.is_empty());
        let lost = search(paths.clone(), Query { mode: Mode::Duplicates, ..Default::default() }, None, None, &Default::default()).unwrap();
        assert!(lost.hits.is_empty());
        assert_eq!(lost.errors.len(), 4);
    }

    fn fs_gone(from: &Path, to: &Path) {
        std::fs::rename(from, to).unwrap();
        assert!(!from.exists());
    }
}
