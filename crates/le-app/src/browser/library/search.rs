//! Library operations read only saved versions of the visible projects.
use super::Progress;
use crate::browser::fingerprints::View;
use le_core::project::{Project, Version, fsio};
use le_core::{Image, find};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod indexed;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Versions,
    Maps,
    Bytes,
    Duplicates,
    Similar,
}
impl Mode {
    pub const ALL: [Self; 5] = [Self::Versions, Self::Maps, Self::Bytes, Self::Duplicates, Self::Similar];
    pub fn label(self) -> &'static str {
        match self {
            Self::Versions => "Saved versions",
            Self::Maps => "Maps",
            Self::Bytes => "Hex bytes",
            Self::Duplicates => "Duplicates",
            Self::Similar => "Similar images",
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Query {
    pub mode: Mode,
    pub text: String,
    pub changed: bool,
    pub min: String,
    pub max: String,
    pub unit: String,
    pub start: String,
    pub end: String,
    pub reference_element: Option<String>,
}
#[derive(Clone)]
pub(super) struct Hit {
    pub path: PathBuf,
    pub project_id: String,
    pub project: String,
    pub version_id: String,
    pub version: String,
    pub element_id: String,
    pub element_name: String,
    pub element_index: usize,
    pub multiple: bool,
    pub hash: String,
    pub size: usize,
    pub reason: String,
    pub targets: Option<Box<SavedMatches>>,
    pub selected: bool,
    pub original: bool,
    pub exact: bool,
    pub score: f64,
}

#[derive(Clone, Debug, PartialEq)]
struct MapTarget {
    pack: String,
    id: String,
    digest: String,
    name: String,
}

#[derive(Clone, Debug, PartialEq)]
enum Target {
    Byte(usize),
    Cell(Arc<MapTarget>, usize, usize, usize),
    Axis(Arc<MapTarget>, usize),
}

/// Keep search coordinates independent of the human-readable result row.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedMatches {
    project: String,
    version: String,
    element: String,
    hash: String,
    targets: Arc<[Target]>,
    current: usize,
    truncated: bool,
}

#[derive(Default)]
pub(super) struct Results {
    pub hits: Vec<Hit>,
    pub errors: Vec<String>,
    /// Projects left out because their fingerprints were not ready.
    pub waiting: usize,
    /// How the answer was narrowed down, when not every image was compared.
    pub note: Option<String>,
}

enum Filter {
    Versions,
    Maps { text: String, changed: bool, min: Option<f64>, max: Option<f64>, unit: String },
    Bytes(find::Compiled),
    Similar { bytes: Vec<u8>, range: Range<usize>, reference: (PathBuf, String, usize) },
}

fn bound(s: &str) -> Result<Option<f64>, String> {
    if s.trim().is_empty() {
        return Ok(None);
    }
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map(Some).ok_or_else(|| "Enter a finite value or leave the bound empty.".into())
}
fn offset(s: &str, fallback: usize) -> Result<usize, String> {
    if s.trim().is_empty() {
        return Ok(fallback);
    }
    usize::from_str_radix(s.trim().trim_start_matches("0x").trim_start_matches("0X"), 16)
        .map_err(|_| "Enter a hexadecimal file offset.".into())
}

impl Query {
    fn compile(&self, reference: Option<(PathBuf, Option<String>)>) -> Result<Filter, String> {
        match self.mode {
            Mode::Versions | Mode::Duplicates => Ok(Filter::Versions),
            Mode::Maps => {
                let (min, max) = (bound(&self.min)?, bound(&self.max)?);
                if min.zip(max).is_some_and(|(a, b)| a > b) {
                    return Err("Minimum exceeds maximum.".into());
                }
                Ok(Filter::Maps {
                    text: self.text.trim().to_lowercase(),
                    changed: self.changed,
                    min,
                    max,
                    unit: self.unit.trim().to_string(),
                })
            }
            Mode::Bytes => {
                if self.text.trim().is_empty() {
                    return Err("Enter a byte pattern.".into());
                }
                let q = find::Query { text: self.text.clone(), ..Default::default() };
                find::compile(&q, &Default::default()).map(Filter::Bytes)
            }
            Mode::Similar => {
                let (path, version) = reference.ok_or("Select a reference project first.")?;
                let p = Project::open_read_only(&path).map_err(|e| e.to_string())?;
                let id = version.unwrap_or_else(|| p.versions().original_version_id.clone());
                let index = match &self.reference_element {
                    Some(element) => {
                        p.manifest().elements.iter().position(|e| &e.element_id == element).ok_or("Reference element no longer exists.")?
                    }
                    None => 0,
                };
                let bytes = p.rebuild_version(&id, index).map_err(|e| e.to_string())?;
                let range = offset(&self.start, 0)?..offset(&self.end, bytes.len())?;
                if range.is_empty() || range.end > bytes.len() {
                    return Err("Choose a nonempty range inside the reference.".into());
                }
                Ok(Filter::Similar { bytes, range, reference: (path, id, index) })
            }
        }
    }
}

impl Filter {
    fn matches(
        &self,
        p: &Project,
        path: &Path,
        id: &str,
        index: usize,
        bytes: &[u8],
        targets: &mut Vec<Target>,
        limit: usize,
    ) -> Option<(String, bool, f64)> {
        match self {
            Self::Versions => Some((String::new(), false, 0.)),
            Self::Bytes(q) => {
                let found = find::find_all(q, bytes, &Default::default(), limit + 1);
                let first = *found.starts.first()?;
                targets.extend(found.starts.into_iter().map(Target::Byte));
                Some((format!("Hex match at 0x{first:X}"), false, 0.))
            }
            Self::Similar { bytes: source, range, reference } => {
                if (reference.0 == path && reference.1 == id && reference.2 == index) || bytes.len() < range.end {
                    return None;
                }
                let exact = source.as_slice() == bytes;
                let score = le_core::compare::agreement(source, bytes, range.clone(), 0);
                let reason = if exact {
                    "Identical image".into()
                } else {
                    format!("Similar · {:.3}% equal bytes at 0x{:X}–0x{:X}", score * 100., range.start, range.end - 1)
                };
                Some((reason, exact, score))
            }
            Self::Maps { text, changed, min, max, unit } => {
                let element = &p.manifest().elements[index].element_id;
                let image = Image::with_baseline(p.original(index)?.to_vec(), bytes.to_vec())?;
                let mut first = String::new();
                let values = min.is_some() || max.is_some();
                let maps = p.pack_list().filter(|(_, on)| *on).flat_map(|(pack, _)| pack.maps.iter().map(move |m| (&pack.pack_id, m)));
                'maps: for (pack, map) in maps {
                    if &map.element_id != element
                        || (!unit.is_empty() && map.unit.trim() != unit)
                        || (!text.is_empty() && ![&map.name, &map.symbol, &map.map_id].iter().any(|s| s.to_lowercase().contains(text)))
                    {
                        continue;
                    }
                    let edited = map.is_changed(&image);
                    if *changed && !edited {
                        continue;
                    }
                    let key = Arc::new(MapTarget {
                        pack: pack.clone(),
                        id: map.map_id.clone(),
                        name: map.name.clone(),
                        digest: fsio::sha256_hex(&serde_json::to_vec(map).ok()?),
                    });
                    let status = if edited { "changed" } else { "unchanged" };
                    let label = || format!("{} {} · {status}", map.symbol, map.name).trim().to_string();
                    for row in 0..map.rows as usize {
                        for col in 0..map.columns as usize {
                            let Some(raw) = map.raw_at(&image, row, col) else { continue };
                            let v = map.value_of(raw);
                            if values && (!v.is_finite() || min.is_some_and(|lo| v < lo) || max.is_some_and(|hi| v > hi)) {
                                continue;
                            }
                            if !values && *changed && map.original_raw_at(&image, row, col) == Some(raw) {
                                continue;
                            }
                            if first.is_empty() {
                                first = label();
                                if values || *changed {
                                    first.push_str(&format!(" · R{} C{}  {v} {}", row + 1, col + 1, map.unit));
                                }
                            }
                            targets.push(Target::Cell(key.clone(), row, col, map.cell_offset(row, col)));
                            if targets.len() > limit {
                                break 'maps;
                            }
                            if !values && !*changed {
                                continue 'maps;
                            }
                        }
                    }
                    if *changed && !values {
                        for dir in [le_core::maps::AxisDir::X, le_core::maps::AxisDir::Y] {
                            for i in 0..map.axis_len(dir) {
                                if map.breakpoint_changed(dir, i, &image)
                                    && let Some(at) = map.axis_offset(dir, i)
                                {
                                    if first.is_empty() {
                                        first = format!("{} · {} axis {}", label(), dir.label(), i + 1);
                                    }
                                    targets.push(Target::Axis(key.clone(), at));
                                    if targets.len() > limit {
                                        break 'maps;
                                    }
                                }
                            }
                        }
                    }
                }
                (!targets.is_empty()).then_some((first, false, 0.))
            }
        }
    }
}

pub(super) fn search(
    paths: Vec<PathBuf>,
    query: Query,
    reference: Option<(PathBuf, Option<String>)>,
    fingerprints: Option<View>,
    progress: &Progress,
) -> Result<Results, String> {
    let filter = query.compile(reference)?;
    let mut found = Results::default();
    // Only what the fingerprints can answer goes to them: which images are
    // the same, and which are alike.
    match fingerprints.filter(|_| matches!(query.mode, Mode::Duplicates | Mode::Similar)) {
        Some(view) => indexed::search(&paths, &filter, &view, progress, &mut found)?,
        None => scan(&paths, &filter, progress, 0, &mut found)?,
    }
    if query.mode == Mode::Duplicates {
        let mut copies = HashMap::<String, usize>::new();
        for h in &found.hits {
            *copies.entry(h.hash.clone()).or_default() += 1;
        }
        found.hits.retain(|h| copies[&h.hash] > 1);
        found.hits.sort_by(|a, b| a.hash.cmp(&b.hash));
        for h in &mut found.hits {
            h.reason = format!("{} identical · {}", copies[&h.hash], h.hash.chars().take(12).collect::<String>());
        }
    } else if query.mode == Mode::Similar {
        found.hits.sort_by(|a, b| b.exact.cmp(&a.exact).then_with(|| b.score.total_cmp(&a.score)));
    }
    Ok(found)
}

/// Open each project and check every saved image of it. `done` is how many
/// projects were dealt with before these, for the progress count.
fn scan(paths: &[PathBuf], filter: &Filter, progress: &Progress, done: usize, found: &mut Results) -> Result<(), String> {
    // Bound retained locations across a whole library, not just each image.
    let mut remaining = 65_536usize;
    for (i, path) in paths.iter().enumerate() {
        progress.step(done + i)?;
        let p = match Project::open_read_only(path) {
            Ok(p) => p,
            Err(e) => {
                found.errors.push(format!("{} · {e}", path.display()));
                continue;
            }
        };
        for index in 0..p.manifest().elements.len() {
            for v in &p.versions().versions {
                progress.step(done + i)?;
                found.hits.extend(check(filter, &p, path, v, index, &mut remaining, &mut found.errors));
            }
        }
    }
    Ok(())
}

/// One saved image of an open project: its row when the filter matches it.
fn check(
    filter: &Filter,
    p: &Project,
    path: &Path,
    v: &Version,
    index: usize,
    remaining: &mut usize,
    errors: &mut Vec<String>,
) -> Option<Hit> {
    let source = &p.manifest().elements[index];
    let element = &source.element_id;
    let bytes = match p.version_bytes(&v.version_id, index) {
        Ok(bytes) => bytes,
        Err(e) => {
            errors.push(format!("{} · {} · {e}", path.display(), v.name));
            return None;
        }
    };
    let Some(meta) = v.elements.get(element) else {
        errors.push(format!("{} · {} · missing element {}", path.display(), v.name, source.name));
        return None;
    };
    let mut points = Vec::new();
    let limit = (*remaining).clamp(1, 4096);
    let (mut reason, exact, score) = filter.matches(p, path, &v.version_id, index, &bytes, &mut points, limit)?;
    let targets = if points.is_empty() {
        None
    } else {
        let truncated = points.len() > limit;
        points.truncate(limit);
        *remaining = remaining.saturating_sub(points.len());
        if truncated {
            reason.push_str(&format!(" · first {limit} matches"));
        } else if points.len() > 1 {
            reason.push_str(&format!(" · {} matches", points.len()));
        }
        Some(Box::new(SavedMatches {
            project: p.manifest().project_id.clone(),
            version: v.version_id.clone(),
            element: element.clone(),
            hash: meta.sha256.clone(),
            targets: points.into(),
            current: 0,
            truncated,
        }))
    };
    let original = p.versions().original_version_id == v.version_id;
    if reason.is_empty() {
        reason = if original { "Original".into() } else { "Saved version".into() };
    }
    Some(Hit {
        targets,
        path: path.to_owned(),
        project_id: p.manifest().project_id.clone(),
        project: p.manifest().name.clone(),
        version_id: v.version_id.clone(),
        version: v.name.clone(),
        element_id: element.clone(),
        hash: meta.sha256.clone(),
        element_name: source.name.clone(),
        element_index: index,
        multiple: p.element_count() > 1,
        size: bytes.len(),
        reason,
        selected: false,
        original,
        exact,
        score,
    })
}

impl SavedMatches {
    pub(crate) fn reveal(&self, editor: &mut crate::EditorWindow) -> bool {
        let Some(project) = editor.project.as_ref() else { return false };
        let bytes = editor.grid.image.data();
        let hash = project.version(&self.version).and_then(|v| v.elements.get(&self.element)).map(|h| &h.sha256);
        if self.project != project.manifest().project_id
            || self.version != project.versions().working_base_version_id
            || self.element != project.active_element().element_id
            || hash != Some(&self.hash)
            || fsio::sha256_hex(bytes) != self.hash
        {
            editor.report_problem(
                "The saved image changed or this editor contains a different draft. Search again before navigating.".into(),
            );
            return false;
        }
        let (key, cell, at) = match &self.targets[self.current] {
            Target::Byte(at) => (None, None, *at),
            Target::Cell(key, r, c, at) => (Some(key), Some((*r, *c)), *at),
            Target::Axis(key, at) => (Some(key), None, *at),
        };
        if at >= bytes.len() {
            return false;
        }
        if let Some(key) = key {
            let matched =
                project.pack_list().find(|(p, on)| *on && p.pack_id == key.pack).and_then(|(pack, _)| pack.map(&key.id)).is_some_and(|m| {
                    m.element_id == self.element && serde_json::to_vec(m).is_ok_and(|data| fsio::sha256_hex(&data) == key.digest)
                });
            if !matched {
                editor.report_problem("The matched map definition changed. Search saved versions again.".into());
                return false;
            }
            if let Some(cell) = cell {
                editor.maps.reveal_search_cell(project, &key.pack, &key.id, cell);
            } else {
                editor.maps.pick(project, &key.pack, &key.id);
            }
        }
        editor.grid.jump(at);
        if editor.grid.cursor != at {
            editor.grid.set_mode(le_core::DataMode::U8);
            editor.grid.jump(at);
        }
        true
    }

    pub(crate) fn show(&mut self, ctx: &eframe::egui::Context, editor: &mut crate::EditorWindow) -> bool {
        use eframe::egui;
        let mut open = true;
        let mut jump = false;
        egui::Window::new("Saved search matches")
            .id(egui::Id::unique(("saved-search", ctx.viewport_id())))
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                let n = self.targets.len();
                ui.horizontal(|ui| {
                    if ui.add_enabled(n > 1, egui::Button::new("Previous match")).clicked() {
                        self.current = (self.current + n - 1) % n;
                        jump = true;
                    }
                    ui.label(format!("{} of {}{}", self.current + 1, n, if self.truncated { "+" } else { "" }));
                    if ui.add_enabled(n > 1, egui::Button::new("Next match")).clicked() {
                        self.current = (self.current + 1) % n;
                        jump = true;
                    }
                });
                let label = match &self.targets[self.current] {
                    Target::Byte(at) => format!("0x{at:X}"),
                    Target::Cell(map, r, c, at) => format!("{} · R{} C{} · 0x{at:X}", map.name, r + 1, c + 1),
                    Target::Axis(map, at) => format!("{} · axis · 0x{at:X}", map.name),
                };
                jump |= ui.link(label).clicked();
                if self.truncated {
                    ui.weak("Only the first matches are shown. Narrow the search for more.");
                }
            });
        open && (!jump || self.reveal(editor))
    }
}

#[cfg(test)]
mod location_tests {
    use super::*;
    use crate::services::extensions::tests::TempDir;
    use le_core::maps::{MapDef, Origin, Pack};
    use le_core::project::VersionProps;
    #[test]
    fn saved_cells_and_byte_offsets_navigate_in_the_second_memory_and_reject_stale_drafts() {
        let dir = TempDir::new("saved-match-navigation");
        let mut p = super::super::tests::two_memories(&dir.0);
        let root = p.root().to_path_buf();
        let mut pack = Pack::new("Test", Origin::User);
        pack.maps.push(MapDef::new("Limits", &p.manifest().elements[1].element_id, 8, 4, 1, le_core::DataMode::U8));
        p.save_pack(pack).unwrap();
        let mut bytes = vec![0; p.working(1).unwrap().len()];
        bytes[9] = 37;
        bytes[11] = 37;
        let saved = p.import_version(&p.root_version_id().to_owned(), 1, bytes, VersionProps::named("Saved")).unwrap();
        p.switch_working_copy(&saved).unwrap();
        drop(p);
        let run = |query| {
            search(vec![root.clone()], query, None, None, &Default::default())
                .unwrap()
                .hits
                .into_iter()
                .find(|h| h.version_id == saved && h.element_index == 1)
                .unwrap()
                .targets
                .unwrap()
        };
        let mut cells = run(Query { mode: Mode::Maps, text: "limits".into(), min: "37".into(), max: "37".into(), ..Default::default() });
        let mut bytes = run(Query { mode: Mode::Bytes, text: "25".into(), ..Default::default() });
        assert_eq!(cells.targets.len(), 2);
        assert_eq!(bytes.targets.len(), 2);
        let mut app = crate::tests::app(&eframe::egui::Context::default());
        assert!(app.load_project(crate::ProjectTarget::Open(root)));
        assert!(app.switch_element(1));
        assert!(cells.reveal(&mut app));
        assert_eq!(app.grid.cursor, 9);
        assert_eq!(app.maps.agent_selection().unwrap()["columnStart"], 1);
        cells.current = 1;
        assert!(cells.reveal(&mut app));
        assert_eq!(app.grid.cursor, 11);
        assert_eq!(app.maps.agent_selection().unwrap()["columnStart"], 3);
        assert!(bytes.reveal(&mut app));
        assert_eq!(app.grid.cursor, 9);
        app.grid.image.write(11, &[0]);
        bytes.current = 1;
        assert!(!bytes.reveal(&mut app));
        assert_eq!(app.grid.cursor, 9);
    }
}
