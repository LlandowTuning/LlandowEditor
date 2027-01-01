//! Index into the project's version records. Avoid copying every record and
//! searching the tree for each visible row on every repaint.
use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub(super) struct Row {
    pub index: usize,
    pub depth: usize,
}

#[derive(PartialEq)]
struct Query {
    sort: Sort,
    descending: bool,
    filter: Filter,
    folder: Option<String>,
    text: String,
}

#[derive(Default)]
pub(super) struct History {
    digest: Option<String>,
    first_source: Option<String>,
    tree: Vec<Row>,
    query: Option<Query>,
    pub has_change_dates: bool,
    pub imported: usize,
    pub notes: usize,
    pub visible: Vec<Row>,
}

/// Walk the display tree in file order. Several versions can sit at the top
/// level even when their stored deltas all depend on the same first image.
pub(super) fn tree(versions: &[Version]) -> Vec<Row> {
    let mut children: HashMap<Option<&str>, Vec<usize>> = HashMap::new();
    for (index, v) in versions.iter().enumerate() {
        children.entry(v.display_parent_id()).or_default().push(index);
    }
    let mut rows = Vec::with_capacity(versions.len());
    let roots = children.remove(&None).unwrap_or_default();
    let mut stack: Vec<_> = roots.into_iter().rev().map(|index| Row { index, depth: 0 }).collect();
    while let Some(row) = stack.pop() {
        rows.push(row);
        if let Some(next) = children.remove(&Some(versions[row.index].version_id.as_str())) {
            stack.extend(next.into_iter().rev().map(|index| Row { index, depth: row.depth + 1 }));
        }
    }
    rows
}

impl History {
    pub fn update(&mut self, project: &Project) {
        let digest = project.versions_fingerprint();
        let first = project.manifest().properties.get(le_core::index::keys::IMPORT_SOURCE);
        if digest.is_some() && self.digest.as_deref() == digest && self.first_source.as_ref() == first {
            return;
        }
        let versions = &project.versions().versions;
        self.digest = digest.map(str::to_owned);
        self.first_source = first.cloned();
        self.imported = versions.iter().filter(|v| project.import_path_for(v).is_some()).count();
        self.notes = versions.iter().filter(|v| !v.notes.trim().is_empty()).count();
        self.has_change_dates = versions.iter().any(|v| v.source_changed_at().is_some());
        self.tree = tree(versions);
        self.query = None;
    }

    // The parent Side is replaced on changes to details, including extra
    // fields which can affect the search results.
    pub fn filter(&mut self, project: &Project, details: &VersionDetailsFile, ui: &VersionsUi) {
        let query = Query {
            folder: ui.folder_filter.clone(),
            sort: ui.sort,
            descending: ui.descending,
            filter: ui.filter,
            text: ui.search.trim().to_lowercase(),
        };
        if self.query.as_ref() == Some(&query) {
            return;
        }
        let versions = &project.versions().versions;
        let rows = &mut self.visible;
        rows.clear();
        if query.sort == Sort::Tree {
            rows.extend_from_slice(&self.tree);
        } else {
            rows.extend((0..versions.len()).map(|index| Row { index, depth: 0 }));
        }
        rows.retain(|row| {
            let v = &versions[row.index];
            if let Some(folder) = &query.folder
                && !details.folders.get(folder).is_some_and(|ids| ids.contains(&v.version_id))
            {
                return false;
            }
            let source = project.import_path_for(v);
            if (query.filter == Filter::Imported && source.is_none()) || (query.filter == Filter::Notes && v.notes.trim().is_empty()) {
                return false;
            }
            query.text.is_empty()
                || [v.name.as_str(), &v.notes, &v.state, source.unwrap_or_default()].iter().any(|t| t.to_lowercase().contains(&query.text))
                || details.versions.get(&v.version_id).is_some_and(|e| e.text().to_lowercase().contains(&query.text))
        });
        match query.sort {
            Sort::Tree => {}
            Sort::Name => rows.sort_by_cached_key(|row| {
                let v = &versions[row.index];
                (v.name.to_lowercase(), &v.created_at)
            }),
            Sort::Date => rows.sort_by_key(|row| &versions[row.index].created_at),
            Sort::Changed => rows.sort_by_key(|row| {
                let at = versions[row.index].source_changed_at();
                // Keep missing dates last even after reversing the rows below.
                (at.is_none() != query.descending, at)
            }),
            Sort::State => rows.sort_by_cached_key(|row| {
                let v = &versions[row.index];
                (v.state.trim().is_empty(), v.state.to_lowercase(), v.name.to_lowercase())
            }),
        }
        if query.sort != Sort::Tree && query.descending {
            rows.reverse();
        }
        self.query = Some(query);
    }
}

#[cfg(test)]
#[test]
fn deep_histories_are_walked_without_recursing_or_reordering_siblings() {
    let mut versions: Vec<_> = (0..10_000)
        .map(|i| Version {
            version_id: i.to_string(),
            parent_id: (i != 0).then(|| (i - 1).to_string()),
            import_path: None,
            name: String::new(),
            notes: String::new(),
            state: String::new(),
            created_at: String::new(),
            elements: BTreeMap::new(),
            extra: Default::default(),
        })
        .collect();
    versions.last_mut().unwrap().parent_id = Some("0".into());
    let rows = tree(&versions);
    assert_eq!(rows.len(), versions.len());
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row.index, i);
        assert_eq!(row.depth, if i == 9999 { 1 } else { i });
    }
}
