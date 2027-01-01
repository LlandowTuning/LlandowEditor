//! Display the project and each read-only source as independent roots.
//! All map indices still refer to project.pack_list(), including hidden packs.
use super::*;
use crate::services::ident::MapGroup;
use le_core::project::diagnostics::DiagnosticSource;
use le_services::ui::MapProvider;
use list::Row;

pub(super) const PROJECT: &str = "@project";
pub(super) const IMPORTS: &str = "@imports";
const DIAGNOSTICS: &str = "@diagnostics";

/// Build choices from the full project, independently of temporary search,
/// favourites, tree folds or hidden roots. No provider is called.
pub(super) fn sources(project: &Project, providers: &[MapProvider], diagnostics: Option<&DiagnosticSource>) -> Vec<(String, String)> {
    let mut roots = std::collections::BTreeMap::new();
    let mut single = Vec::new();
    for (pack, _) in project.pack_list() {
        match branch(pack, providers) {
            Some((key, title)) => {
                roots.insert(key, title);
            }
            None => single.push((pack.pack_id.clone(), label(pack, providers))),
        }
    }
    if let Some(report) = diagnostics {
        if let Some((key, title)) = diagnostic_branch(providers, report) {
            roots.insert(key, title);
        } else {
            single.push((DIAGNOSTICS.to_owned(), "Saved DTC table".to_owned()));
        }
    }
    roots.remove(PROJECT);
    let imports = roots.remove(IMPORTS).map(|name| (IMPORTS.to_owned(), name));
    std::iter::once((PROJECT.to_owned(), DEFAULT_PACK_NAME.to_owned())).chain(roots).chain(imports).chain(single).collect()
}

pub(super) fn visible(pack: &Pack, providers: &[MapProvider], hidden: &HashSet<String>) -> bool {
    hidden.is_empty()
        || !match branch(pack, providers) {
            Some((key, _)) => hidden.contains(&key),
            None => hidden.contains(&pack.pack_id),
        }
}

fn detector(pack: &Pack) -> Option<&str> {
    if pack.origin != Origin::Scan {
        return None;
    }
    pack.owner.as_deref()?.split_once(':').map(|(id, _)| id)
}

fn provider<'a>(providers: &'a [MapProvider], id: &str) -> Option<&'a MapProvider> {
    providers.iter().find(|p| p.identification == Some(id) || p.detectors.iter().any(|(d, _)| *d == id))
}

fn provider_key(id: &str) -> String {
    format!("@provider/{id}")
}

fn branch(pack: &Pack, providers: &[MapProvider]) -> Option<(String, String)> {
    if !pack.is_source() {
        return Some((PROJECT.into(), DEFAULT_PACK_NAME.into()));
    }
    if pack.origin == Origin::Imported {
        return Some((IMPORTS.into(), "Imported maps".into()));
    }
    let id = detector(pack)?;
    if let Some(p) = provider(providers, id) {
        return Some((provider_key(p.id), p.title.into()));
    }
    // A project can be opened by an editor without its original extension.
    MapGroup::group_of(pack).map(|_| (provider_key(id), format!("{id} maps")))
}

pub(super) fn label(pack: &Pack, providers: &[MapProvider]) -> String {
    if pack.origin == Origin::Imported {
        return import_ui::imported_label(pack);
    }
    if let Some(id) = detector(pack) {
        if let Some(group) = MapGroup::group_of(pack) {
            return group.title().into();
        }
        if let Some((_, title)) = provider(providers, id).and_then(|p| p.detectors.iter().find(|(d, _)| *d == id)) {
            return (*title).into();
        }
    }
    pack.display_name().into_owned()
}

fn diagnostic_branch(providers: &[MapProvider], source: &DiagnosticSource) -> Option<(String, String)> {
    if matches!(source, DiagnosticSource::Mixed) {
        return None;
    }
    if let DiagnosticSource::Provider(id) = source {
        return Some(match provider(providers, id) {
            Some(p) => (provider_key(p.id), p.title.into()),
            None => (provider_key(id), format!("{id} maps")),
        });
    }
    // Older reports have no detector ID. Only use a unique identification
    // provider for those. The viewer always checks the exact memory and bytes.
    let mut candidates = providers.iter().filter(|p| p.identification.is_some());
    let p = candidates.next()?;
    candidates.next().is_none().then(|| (provider_key(p.id), p.title.into()))
}

impl MapsUi {
    pub(crate) fn set_map_providers(&mut self, providers: &[MapProvider]) {
        if self.map_providers != providers {
            self.map_providers.clear();
            self.map_providers.extend_from_slice(providers);
            self.row_cache = None;
            self.bands_for = None;
        }
    }

    pub(super) fn show_project_maps(&mut self) {
        self.folded.remove(PROJECT);
        if self.controls.hidden_sources.remove(PROJECT) {
            self.bands_for = None;
        }
    }

    pub(super) fn unfold_pack(&mut self, project: &Project, pack_id: &str) {
        self.folded.remove(pack_id);
        if let Some((key, _)) = project.pack(pack_id).and_then(|p| branch(p, &self.map_providers)) {
            if key == PROJECT {
                // Keep the destination visible after creating or copying an editable map.
                self.show_project_maps();
            } else {
                self.folded.remove(&key);
            }
        }
    }
}

#[derive(Default)]
struct Section {
    title: String,
    packs: Vec<usize>,
    count: usize,
    dtc: bool,
}

/// Regroup whole pack blocks once when the filtered row cache changes. Never
/// move a map to another pack or treat equal map addresses as duplicates.
pub(super) fn arrange(
    rows: Vec<Row>,
    packs: &[(&Pack, bool)],
    default: Option<usize>,
    providers: &[MapProvider],
    folded: &HashSet<String>,
    hidden: &HashSet<String>,
    diagnostics: Option<&DiagnosticSource>,
) -> Vec<Row> {
    let mut roots = std::collections::BTreeMap::<String, Section>::new();
    let mut standalone = Vec::new();
    let mut blocks = vec![Vec::<Row>::new(); packs.len()];
    let mut project = Section { title: DEFAULT_PACK_NAME.into(), ..Default::default() };
    let mut result = Vec::with_capacity(rows.len() + providers.len() + 3);
    let mut iter = rows.into_iter().peekable();
    while let Some(header) = iter.next() {
        let Row::Pack { pi, count, .. } = header else { continue };
        let pack = packs[pi].0;
        let section = match branch(pack, providers) {
            Some((key, _)) if key == PROJECT => Some(&mut project),
            Some((key, title)) => Some(roots.entry(key).or_insert_with(|| Section { title, ..Default::default() })),
            None => None,
        };
        let nested = section.is_some() && Some(pi) != default;
        if let Some(section) = section {
            section.count += count;
            section.packs.push(pi);
        } else {
            standalone.push(pi);
        }
        if Some(pi) != default {
            blocks[pi].push(header);
        }
        while let Some(mut row) = iter.next_if(|r| !matches!(r, Row::Pack { .. })) {
            if nested && let Row::Folder { depth, .. } | Row::Map { depth, .. } = &mut row {
                *depth += 1;
            }
            blocks[pi].push(row);
        }
    }
    let mut separate_table = false;
    if let Some(report) = diagnostics {
        if let Some((key, title)) = diagnostic_branch(providers, report) {
            roots.entry(key).or_insert_with(|| Section { title, ..Default::default() }).dtc = true;
        } else {
            separate_table = true;
        }
    }
    project.packs.sort_by_key(|pi| Some(*pi) != default);
    for section in roots.values_mut() {
        section.packs.sort_by_key(|&pi| {
            let group = MapGroup::group_of(packs[pi].0);
            (group.is_none(), group)
        });
    }
    let imports = roots.remove(IMPORTS).map(|section| (IMPORTS.to_owned(), section));
    for (key, section) in std::iter::once((PROJECT.to_owned(), project)).chain(roots).chain(imports) {
        if hidden.contains(&key) {
            if key == PROJECT {
                result.push(Row::Section { key, title: section.title, count: 0 });
            }
            continue;
        }
        let open = !folded.contains(&key);
        result.push(Row::Section { key, title: section.title, count: section.count });
        if open {
            if section.dtc {
                result.push(Row::Diagnostics { depth: 1 });
            }
            for pi in section.packs {
                result.append(&mut blocks[pi]);
            }
        }
    }
    for pi in standalone {
        if !hidden.contains(&packs[pi].0.pack_id) {
            result.append(&mut blocks[pi]);
        }
    }
    if separate_table && !hidden.contains(DIAGNOSTICS) {
        result.push(Row::Diagnostics { depth: 0 });
    }
    result
}

pub(super) fn pack_depth(pack: &Pack, providers: &[MapProvider]) -> usize {
    usize::from(branch(pack, providers).is_some())
}
