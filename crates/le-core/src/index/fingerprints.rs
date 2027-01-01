//! Library fingerprints: for every saved image of every project in the index,
//! its SHA-256, its length and its content sketches ([`super::sketch`]), so
//! that "which projects hold this image" and "which saved images are like
//! this one" are answered without opening a project.
//!
//! - **A cache, beside the index.** It has its own file
//!   ([`file_beside`]) and its own format number ([`FINGERPRINT_SCHEMA`]):
//!   a file with another number, for another root or one that does not read
//!   is ignored and made again. Deleting it loses nothing but the time of one
//!   pass. The index's own file and records are not touched by any of this.
//! - **Never the source of truth.** A hash here is the one the project
//!   records for the version; whatever acts on a result opens the project and
//!   checks it again.
//! - **Each image is read once.** A project's record carries the stamp of the
//!   summary it was read under, so an unchanged project is not opened again.
//!   When a project did change, an image whose SHA-256 and length the old
//!   record already holds keeps its sketches: only new images are read
//!   ([`read_project`]).
//!
//! # Size
//!
//! An image costs its two IDs, its hash, its length and one 256-byte sketch:
//! about 0.6 KiB in memory and about 0.75 KiB in the file, where the sketch
//! and the hash are written in hex. A library of 40,000 saved images takes
//! roughly 24 MB of memory and a file of roughly 30 MB.

use std::collections::HashMap;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Entry, Stamp, sketch};
use crate::project::fsio::{atomic_write, read_bounded, read_confined};
use crate::project::{OLDEST_VERSIONS_READ, Project, VERSIONS, VERSIONS_SCHEMA_VERSION, VersionsFile, is_safe_id};

/// The format number of the fingerprint cache file. It lives outside any
/// project and is only a cache: a file with any other number (older or newer)
/// is ignored and rebuilt, so a bump needs no migration and no fixture. A new
/// sketch kind needs no bump: it is one more entry in each image's list.
pub const FINGERPRINT_SCHEMA: u32 = 1;

/// The largest cache file that is read: room for several hundred thousand
/// saved images. A larger file is treated as unreadable.
const MAX_FILE_BYTES: u64 = 512 << 20;

/// The longest sketch of a kind this build does not know that is kept.
const MAX_SKETCH_BYTES: usize = 64 << 10;

/// Where the fingerprints for an index cached in `index_file` are kept: in the
/// same folder, under the same name with `.fingerprints.json` at the end.
pub fn file_beside(index_file: &Path) -> PathBuf {
    index_file.with_extension("fingerprints.json")
}

/// One content sketch of an image, with the number that says how it was made.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Sketch {
    /// See [`super::sketch`]: [`sketch::SAME_OFFSET`] is the only kind so far.
    pub kind: u32,
    /// The sketch itself, in hex in the file.
    #[serde(with = "hex")]
    pub data: Vec<u8>,
}

/// Every sketch this build makes of an image.
pub fn sketches_of(image: &[u8]) -> Vec<Sketch> {
    vec![Sketch { kind: sketch::SAME_OFFSET, data: sketch::same_offset(image).to_vec() }]
}

/// One element of one saved version: what identifies its bytes, and its sketches.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImagePrint {
    pub version_id: String,
    pub element_id: String,
    /// As `versions/versions.json` records it: lower-case hex.
    pub sha256: String,
    pub length: u64,
    #[serde(default)]
    pub sketches: Vec<Sketch>,
}

impl ImagePrint {
    /// The print of bytes that are at hand and belong to no project: a file
    /// about to be imported, or the reference of a search. The IDs are empty.
    pub fn of(image: &[u8]) -> Self {
        Self {
            version_id: String::new(),
            element_id: String::new(),
            sha256: crate::project::fsio::sha256_hex(image),
            length: image.len() as u64,
            sketches: sketches_of(image),
        }
    }

    /// The sketch of one kind, when the image has it.
    pub fn sketch(&self, kind: u32) -> Option<&[u8]> {
        self.sketches.iter().find(|s| s.kind == kind).map(|s| s.data.as_slice())
    }

    /// The same bytes: equal length and equal SHA-256.
    pub fn same_image(&self, other: &ImagePrint) -> bool {
        self.length == other.length && self.sha256 == other.sha256
    }

    /// Has every sketch this build makes, so the image need not be read.
    fn is_complete(&self) -> bool {
        sketch::KINDS.iter().all(|&kind| self.sketch(kind).is_some())
    }

    fn checks_out(&self) -> bool {
        is_safe_id(&self.version_id)
            && is_safe_id(&self.element_id)
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            && self.sketches.iter().all(|s| match s.kind {
                sketch::SAME_OFFSET => s.data.len() == sketch::BYTES,
                _ => s.data.len() <= MAX_SKETCH_BYTES,
            })
    }
}

/// What the cache holds for one project.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPrints {
    /// The project folder relative to the root, as in the index.
    pub rel_path: String,
    /// The stamp of the project's summary when this record was made: the key
    /// that says the project need not be read again. `None` is never current.
    #[serde(default)]
    pub stamp: Option<Stamp>,
    /// Every element of every saved version that could be read.
    #[serde(default)]
    pub images: Vec<ImagePrint>,
    /// What could not be read, in words for the user: why the project did not
    /// open, or a version and its reason. Such a project is tried again on
    /// every pass.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

impl ProjectPrints {
    pub fn image(&self, version_id: &str, element_id: &str) -> Option<&ImagePrint> {
        self.images.iter().find(|i| i.version_id == version_id && i.element_id == element_id)
    }

    /// Made from the project as the index entry describes it now.
    pub fn is_current(&self, entry: &Entry) -> bool {
        self.rel_path == entry.rel_path && self.stamp.is_some() && self.stamp == entry.stamp
    }

    fn checks_out(&self) -> bool {
        super::is_plain_relative(&self.rel_path) && self.images.iter().all(ImagePrint::checks_out)
    }
}

/// The fingerprint cache of one projects root.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Fingerprints {
    schema_version: u32,
    /// The root this cache describes, as the index names it.
    root: String,
    /// Sorted by `rel_path`, one record per project.
    projects: Vec<ProjectPrints>,
}

impl Fingerprints {
    pub fn empty(root: &Path) -> Self {
        Self { schema_version: FINGERPRINT_SCHEMA, root: root.to_string_lossy().into_owned(), projects: Vec::new() }
    }

    /// The saved cache for `root`, or `None` when it is missing, unreadable,
    /// for another root or of another format number. `None` just means "read
    /// the projects again". A record that does not check out (a path that is
    /// not a plain relative one, an ID or hash of the wrong shape, a sketch of
    /// the wrong size) is dropped whole, so its project is read again.
    pub fn load(file: &Path, root: &Path) -> Option<Self> {
        let bytes = read_bounded(file, MAX_FILE_BYTES).ok()?;
        let mut prints: Fingerprints = serde_json::from_slice(&bytes).ok()?;
        if prints.schema_version != FINGERPRINT_SCHEMA || prints.root != root.to_string_lossy() {
            return None;
        }
        prints.projects.retain(ProjectPrints::checks_out);
        prints.projects.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        prints.projects.dedup_by(|later, first| later.rel_path == first.rel_path);
        Some(prints)
    }

    /// The bytes [`Fingerprints::write_encoded`] writes. Split from the
    /// writing so a caller that shares the cache can let go of it first.
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(io::Error::other)
    }

    /// Put encoded fingerprints in place of `file`, whole or not at all.
    pub fn write_encoded(file: &Path, bytes: &[u8]) -> io::Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        atomic_write(file, bytes)
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        Self::write_encoded(file, &self.encode()?)
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    /// Every record, sorted by `rel_path`.
    pub fn projects(&self) -> &[ProjectPrints] {
        &self.projects
    }

    /// How many saved images have a record.
    pub fn image_count(&self) -> usize {
        self.projects.iter().map(|p| p.images.len()).sum()
    }

    pub fn project(&self, rel_path: &str) -> Option<&ProjectPrints> {
        self.position(rel_path).ok().map(|i| &self.projects[i])
    }

    /// The record for an index entry, when it is current.
    pub fn current(&self, entry: &Entry) -> Option<&ProjectPrints> {
        self.project(&entry.rel_path).filter(|p| p.is_current(entry))
    }

    /// Whether a pass has to look at this project: it has no record, the
    /// record was made under another stamp, or something in it could not be
    /// read last time.
    pub fn needs_reading(&self, entry: &Entry) -> bool {
        self.current(entry).is_none_or(|p| !p.problems.is_empty())
    }

    /// Add a record, or replace the one for the same project.
    pub fn put(&mut self, record: ProjectPrints) {
        match self.position(&record.rel_path) {
            Ok(i) => self.projects[i] = record,
            Err(i) => self.projects.insert(i, record),
        }
    }

    /// Stop trusting a record without losing its sketches: the project is
    /// looked at again on the next pass, whatever its stamp says, and the
    /// images it still holds are not read a second time. For a project this
    /// program has just changed. Returns whether there was a current record.
    pub fn forget_stamp(&mut self, rel_path: &str) -> bool {
        let Ok(i) = self.position(rel_path) else { return false };
        self.projects[i].stamp.take().is_some()
    }

    /// Drop the records `keep` refuses (projects no longer in the index).
    /// Returns how many went.
    pub fn retain(&mut self, mut keep: impl FnMut(&ProjectPrints) -> bool) -> usize {
        let before = self.projects.len();
        self.projects.retain(|p| keep(p));
        before - self.projects.len()
    }

    /// Every saved image with these bytes, with the project that holds it:
    /// "which projects hold this image".
    pub fn holders<'a>(&'a self, sha256: &str, length: u64) -> Vec<Candidate<'a>> {
        let all = self.projects.iter().flat_map(|p| p.images.iter().map(move |image| (p, image)));
        all.filter(|(_, image)| image.length == length && image.sha256 == sha256)
            .map(|(project, image)| Candidate { project, image, identical: true, estimate: None })
            .collect()
    }

    fn position(&self, rel_path: &str) -> Result<usize, usize> {
        self.projects.binary_search_by(|p| p.rel_path.as_str().cmp(rel_path))
    }
}

/// A saved image a question about the library came up with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate<'a> {
    pub project: &'a ProjectPrints,
    pub image: &'a ImagePrint,
    /// The same bytes as the reference, by length and SHA-256. This is an
    /// answer in itself and needs no comparison.
    pub identical: bool,
    /// [`sketch::estimate`] against the reference: only an order to compare
    /// the real bytes in. `None` when the sketches cannot be compared.
    pub estimate: Option<u64>,
}

/// The saved images of `projects` in the order in which they are worth
/// comparing with `reference` over `range` of it: identical ones first, then
/// by falling [`sketch::estimate`], then those that have none. Images shorter
/// than the range's end are left out, as the comparison itself leaves them
/// out. No file is read.
///
/// The caller compares the real bytes of as many of the first as it likes and
/// shows that figure; an estimate is never shown as the answer. The reference
/// itself, when it is one of the images, is among the identical ones.
pub fn similar<'a>(reference: &ImagePrint, range: Range<u64>, projects: impl IntoIterator<Item = &'a ProjectPrints>) -> Vec<Candidate<'a>> {
    let own = reference.sketch(sketch::SAME_OFFSET);
    let mut out: Vec<Candidate<'a>> = projects
        .into_iter()
        .flat_map(|project| project.images.iter().map(move |image| (project, image)))
        .filter(|(_, image)| image.length >= range.end)
        .map(|(project, image)| {
            let estimate = own
                .zip(image.sketch(sketch::SAME_OFFSET))
                .and_then(|(a, b)| sketch::estimate(a, reference.length, b, image.length, range.clone()));
            Candidate { project, image, identical: reference.same_image(image), estimate }
        })
        .collect();
    // Stable: equal candidates stay in the order the projects were given.
    out.sort_by(|a, b| b.identical.cmp(&a.identical).then(b.estimate.cmp(&a.estimate)));
    out
}

/// What reading one project gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    pub record: ProjectPrints,
    /// Saved images whose bytes were rebuilt for this record. Images the old
    /// record already held are not among them.
    pub images_read: usize,
}

/// Fingerprint the project of an index entry under `root`, reading only the
/// images `known` (the project's record so far) does not already hold by
/// SHA-256 and length.
///
/// When the project's version list names nothing but images `known` holds,
/// the project is not opened at all. Otherwise it is opened read-only, which
/// neither asks for its lock nor writes to it, and each new image is rebuilt
/// and checked against its recorded SHA-256 before it is sketched. What
/// cannot be read is noted in the record's `problems`, and nothing already
/// known is thrown away because of it.
pub fn read_project(root: &Path, entry: &Entry, known: Option<&ProjectPrints>) -> Read {
    let folder = entry.rel_path.split('/').fold(root.to_path_buf(), |p, part| p.join(part));
    let by_content: HashMap<(&str, u64), &ImagePrint> =
        known.into_iter().flat_map(|k| &k.images).filter(|i| i.is_complete()).map(|i| ((i.sha256.as_str(), i.length), i)).collect();
    let reuse = |version_id: &str, element_id: &str, sha256: &str, length: u64| {
        by_content.get(&(sha256, length)).map(|held| ImagePrint {
            version_id: version_id.to_owned(),
            element_id: element_id.to_owned(),
            sha256: sha256.to_owned(),
            length,
            sketches: held.sketches.clone(),
        })
    };
    let mut record = ProjectPrints { rel_path: entry.rel_path.clone(), stamp: entry.stamp, images: Vec::new(), problems: Vec::new() };

    let listed = listed_images(&folder).unwrap_or_default();
    let held: Vec<ImagePrint> =
        listed.iter().filter_map(|(version, element, sha256, length)| reuse(version, element, sha256, *length)).collect();
    if !listed.is_empty() && held.len() == listed.len() {
        record.images = held;
        return Read { record, images_read: 0 };
    }
    let project = match Project::open_read_only(&folder) {
        Ok(project) => project,
        Err(e) => {
            record.problems.push(e.to_string());
            record.images = held;
            return Read { record, images_read: 0 };
        }
    };
    let mut images_read = 0;
    for version in &project.versions().versions {
        for (i, element) in project.manifest().elements.iter().enumerate() {
            let Some(meta) = version.elements.get(&element.element_id) else {
                record.problems.push(format!("{} · missing element {}", version.name, element.name));
                continue;
            };
            if let Some(image) = reuse(&version.version_id, &element.element_id, &meta.sha256, meta.length) {
                record.images.push(image);
                continue;
            }
            match project.version_bytes(&version.version_id, i) {
                Ok(bytes) => {
                    images_read += 1;
                    record.images.push(ImagePrint {
                        version_id: version.version_id.clone(),
                        element_id: element.element_id.clone(),
                        sha256: meta.sha256.clone(),
                        length: meta.length,
                        sketches: sketches_of(&bytes),
                    });
                }
                Err(e) => record.problems.push(format!("{} · {e}", version.name)),
            }
        }
    }
    Read { record, images_read }
}

/// Every element of every version as `versions/versions.json` lists it:
/// (version, element, SHA-256, length). Read without opening the project, to
/// see whether there is anything new in it. `None` when the file does not
/// read as a version list of a schema this build reads; opening the project
/// then says why.
fn listed_images(folder: &Path) -> Option<Vec<(String, String, String, u64)>> {
    let bytes = read_confined(folder, &folder.join(VERSIONS), crate::limits::MAX_PROJECT_JSON_BYTES).ok()?;
    let file: VersionsFile = serde_json::from_slice(&bytes).ok()?;
    if !(OLDEST_VERSIONS_READ..=VERSIONS_SCHEMA_VERSION).contains(&file.schema_version) {
        return None;
    }
    let mut out = Vec::new();
    for version in file.versions {
        for (element, hash) in version.elements {
            out.push((version.version_id.clone(), element, hash.sha256, hash.length));
        }
    }
    Some(out)
}

/// A sketch as lower-case hex text.
mod hex {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(data: &[u8], s: S) -> Result<S::Ok, S::Error> {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut text = String::with_capacity(2 * data.len());
        for &b in data {
            text.push(DIGITS[usize::from(b >> 4)] as char);
            text.push(DIGITS[usize::from(b & 15)] as char);
        }
        s.serialize_str(&text)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        let digit = |c: u8| (c as char).to_digit(16).map(|v| v as u8);
        if !text.len().is_multiple_of(2) {
            return Err(D::Error::custom("a sketch with an odd number of hex digits"));
        }
        text.as_bytes()
            .chunks(2)
            .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
            .collect::<Option<Vec<u8>>>()
            .ok_or_else(|| D::Error::custom("a sketch that is not hex"))
    }
}

#[cfg(test)]
mod tests;
