use super::*;
use le_core::project::fsio;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const FILE: &str = "bank-groups.json";
const LIMIT: u64 = 1 << 20;
/// The number written. Number 1 is the same without `keepInStep`.
const SCHEMA: u32 = le_core::project::BANK_GROUPS_SCHEMA_VERSION;
type Member = (String, String);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    name: String,
    source: Member,
    targets: Vec<Member>,
    /// An edit to one member in its map window is proposed for the others too.
    #[serde(default, rename = "keepInStep")]
    keep_in_step: bool,
}

impl Group {
    fn members(&self) -> impl Iterator<Item = &Member> {
        std::iter::once(&self.source).chain(&self.targets)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    #[serde(rename = "schemaVersion")]
    schema: u32,
    groups: Vec<Group>,
}

impl Saved {
    fn load(p: &Project) -> Result<Self, String> {
        match fsio::read_confined(p.root(), &p.root().join(FILE), LIMIT) {
            Ok(bytes) => Self::parse(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self { schema: SCHEMA, groups: Vec::new() }),
            Err(e) => Err(e.to_string()),
        }
    }

    /// A file of an older number is read as it is. It keeps its number until
    /// the user changes a group, so that reading alone never rewrites it.
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        let saved: Self = serde_json::from_slice(bytes).map_err(|e| format!("{FILE} · {e}"))?;
        if !(1..=SCHEMA).contains(&saved.schema) {
            return Err(format!("Unsupported bank group format {}", saved.schema));
        }
        if saved.schema < 2 && saved.groups.iter().any(|g| g.keep_in_step) {
            return Err(format!("{FILE} · format {} cannot hold keepInStep", saved.schema));
        }
        Ok(saved)
    }

    /// Write the groups in the current format, and give back what is now on disk.
    fn save(mut self, prior: &Self, project: &Project) -> Result<Self, String> {
        if !project.is_writable() {
            return Err("Project is read-only.".into());
        }
        if &Self::load(project)? != prior {
            return Err("Bank groups changed in another window. Reopen the list.".into());
        }
        self.schema = SCHEMA;
        let bytes = serde_json::to_vec_pretty(&self).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("Bank group file would exceed 1 MiB.".into());
        }
        fsio::atomic_write(&project.root().join(FILE), &bytes).map_err(|e| e.to_string())?;
        Ok(self)
    }
}

fn id(packs: Packs<'_>, (pi, mi): MapIndex) -> Member {
    let p = packs[pi].0;
    (p.pack_id.clone(), p.maps[mi].map_id.clone())
}

fn resolve(packs: Packs<'_>, key: &Member) -> Result<MapIndex, String> {
    let (pi, (pack, _)) = packs.iter().enumerate().find(|(_, (p, on))| *on && p.pack_id == key.0).ok_or("Missing or disabled pack")?;
    let mi = pack.maps.iter().position(|m| m.map_id == key.1).ok_or("Missing map")?;
    Ok((pi, mi))
}

fn compare(group: &Group, packs: Packs<'_>, grid: &HexGrid, project: &Project) -> Result<(MapIndex, Vec<MapIndex>, usize), String> {
    let source = resolve(packs, &group.source)?;
    let src = map(packs, source);
    if src.element_id != project.active_element().element_id {
        return Err("Switch to the group's memory to compare its members.".into());
    }
    let mut targets = Vec::new();
    let mut changed = 0;
    for dest in &group.targets {
        let key = resolve(packs, dest)?;
        if key == source || targets.contains(&key) {
            return Err("Duplicate member".into());
        }
        changed += Preview::compare(&src, &map(packs, key), &grid.image)?.changes.len();
        targets.push(key);
    }
    if targets.is_empty() {
        return Err("Select a second member.".into());
    }
    Ok((source, targets, changed))
}

const KEEP_TIP: &str = "While ticked, a change to the cells of one member in its map window is listed for every member first, \
    and then written to all of them as one undo step. Changes made any other way are not copied: the group then shows as differing.";

#[derive(Default)]
pub(super) struct Groups {
    project: String,
    saved: Option<Result<Saved, String>>,
    last: Option<Instant>,
    stamp: Option<DocumentStamp>,
    generation: u64,
    pub alerts: usize,
    /// New whenever `saved` changes, for what a map window works out from it.
    revision: u64,
}

/// Never the same twice in one run, so that what was worked out from one
/// project's groups is not taken for another's.
fn next_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A group kept in step, as one of its members sees it.
pub(in crate::maps_ui) struct Kept {
    pub group: String,
    /// The other members, each a pack ID and a map ID.
    pub others: Vec<Member>,
}

impl Groups {
    pub fn has_groups(&self) -> bool {
        match &self.saved {
            Some(Ok(file)) => !file.groups.is_empty(),
            Some(Err(_)) => true,
            None => false,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The groups kept in step that hold this map. A file that cannot be read
    /// gives none: then no map is changed but the one being edited.
    pub fn kept(&self, pack_id: &str, map_id: &str) -> Vec<Kept> {
        let Some(Ok(file)) = &self.saved else { return Vec::new() };
        let own = |m: &Member| m.0 == pack_id && m.1 == map_id;
        file.groups
            .iter()
            .filter(|g| g.keep_in_step && g.members().any(own))
            .map(|g| Kept { group: g.name.clone(), others: g.members().filter(|m| !own(m)).cloned().collect() })
            .collect()
    }

    /// The first group that holds this map: its name and its members, the
    /// source first. Whether it is kept in step does not matter here.
    pub fn holding(&self, pack_id: &str, map_id: &str) -> Option<(&str, Vec<Member>)> {
        let Some(Ok(file)) = &self.saved else { return None };
        let group = file.groups.iter().find(|g| g.members().any(|m| m.0 == pack_id && m.1 == map_id))?;
        Some((&group.name, group.members().cloned().collect()))
    }

    /// Whether a group holds this map. Asked for every open map window.
    pub fn holds(&self, pack_id: &str, map_id: &str) -> bool {
        let Some(Ok(file)) = &self.saved else { return false };
        file.groups.iter().any(|g| g.members().any(|m| m.0 == pack_id && m.1 == map_id))
    }

    /// Read the file again when the project changed or a few seconds have passed.
    pub fn reload(&mut self, p: &Project) {
        let switched = self.project != p.manifest().project_id;
        if switched || self.last.is_none_or(|at| at.elapsed() > Duration::from_secs(3)) {
            self.project.clone_from(&p.manifest().project_id);
            let next = Saved::load(p);
            if switched || self.saved.as_ref() != Some(&next) {
                self.stamp = None;
                self.revision = next_revision();
            }
            self.saved = Some(next);
            self.last = Some(Instant::now());
        }
    }

    pub fn refresh(&mut self, p: &Project, grid: &HexGrid, packs: Packs<'_>) {
        self.reload(p);
        if self.generation == p.pack_generation() && self.stamp.as_ref().is_some_and(|s| s.matches(grid, Some(p))) {
            return;
        }
        self.alerts = match &self.saved {
            Some(Ok(file)) => file
                .groups
                .iter()
                .filter(|g| {
                    let active =
                        resolve(packs, &g.source).map_or(true, |(pi, mi)| packs[pi].0.maps[mi].element_id == p.active_element().element_id);
                    active && !matches!(compare(g, packs, grid, p), Ok((_, _, 0)))
                })
                .count(),
            _ => 1,
        };
        self.stamp = Some(DocumentStamp::capture(grid, Some(p)));
        self.generation = p.pack_generation();
    }
}

pub(super) struct Editor {
    keys: Vec<MapIndex>,
    source: usize,
    omit: BTreeSet<usize>,
    name: String,
    error: Option<String>,
}

impl Editor {
    pub fn new(keys: Vec<MapIndex>) -> Self {
        Self { keys, source: 0, omit: Default::default(), name: String::new(), error: None }
    }

    fn candidate(&self, packs: Packs<'_>) -> Group {
        Group {
            name: self.name.trim().to_string(),
            source: id(packs, self.keys[self.source]),
            targets: self
                .keys
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != self.source && !self.omit.contains(i))
                .map(|(_, k)| id(packs, *k))
                .collect(),
            keep_in_step: false,
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        open: &mut bool,
        state: &mut Groups,
        packs: Packs<'_>,
        p: &Project,
        grid: &HexGrid,
    ) -> Option<(MapIndex, Vec<MapIndex>)> {
        let mut sync = None;
        let Some(saved) = &state.saved else { return None };
        let mut next = None;
        dialog::window(ctx, "Bank groups").default_width(540.).open(open).show(ctx, |ui| {
            let prior = match saved {
                Ok(file) => file,
                Err(e) => {
                    ui.label(e);
                    return;
                }
            };
            ui.weak("Groups warn about differences. Choose the banks and cells to synchronise in the preview.");
            ui.weak("With Keep in step ticked, an edit in one member’s map window is proposed for every other member as well.");
            egui::ScrollArea::vertical().max_height(460.).show(ui, |ui| {
                for (i, g) in prior.groups.iter().enumerate() {
                    ui.push_id(i, |ui| {
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(&g.name);
                            if ui.add_enabled(p.is_writable(), egui::Button::new("Forget group")).clicked() {
                                let mut file = prior.clone();
                                file.groups.remove(i);
                                next = Some(file);
                            }
                            let mut on = g.keep_in_step;
                            let tick = ui.add_enabled(p.is_writable(), egui::Checkbox::new(&mut on, "Keep in step"));
                            if tick.on_hover_text(KEEP_TIP).changed() {
                                // A map in two such groups would have two sets of maps to follow it.
                                let shares = |x: &Group| x.keep_in_step && x.members().any(|m| g.members().any(|n| n == m));
                                match prior.groups.iter().enumerate().find(|(j, x)| on && *j != i && shares(x)) {
                                    Some((_, other)) => {
                                        self.error = Some(format!(
                                            "A map of {} is already kept in step by {}. Only one group can keep a map in step.",
                                            g.name, other.name
                                        ));
                                    }
                                    None => {
                                        let mut file = prior.clone();
                                        file.groups[i].keep_in_step = on;
                                        next = Some(file);
                                    }
                                }
                            }
                        });
                        match compare(g, packs, grid, p) {
                            Err(e) => {
                                ui.label(format!("Review required · {e}"));
                            }
                            Ok((src, members, n)) => {
                                let m = map(packs, src);
                                ui.label(format!("{} ({:X}h) → {} targets · {n} differing cells", m.name, m.address, members.len()));
                                if ui.button("Review differences…").clicked() {
                                    sync = Some((src, members));
                                }
                            }
                        }
                    });
                }
                if self.keys.len() >= 2 && p.is_writable() {
                    ui.separator();
                    ui.strong("Save selected maps as a group");
                    let label = ui.label("Group name");
                    ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(100)).labelled_by(label.id);
                    ui.weak("Choose one source. Untick deliberate variants to leave them out.");
                    for (i, &key) in self.keys.iter().enumerate() {
                        let m = map(packs, key);
                        ui.push_id(key, |ui| {
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut self.source, i, "Source");
                                let mut include = i == self.source || !self.omit.contains(&i);
                                if ui
                                    .add_enabled(
                                        i != self.source,
                                        egui::Checkbox::new(&mut include, format!("{} ({:X}h)", m.name, m.address)),
                                    )
                                    .changed()
                                {
                                    if include {
                                        self.omit.remove(&i);
                                    } else {
                                        self.omit.insert(i);
                                    }
                                }
                            })
                        });
                    }
                    let g = self.candidate(packs);
                    match compare(&g, packs, grid, p) {
                        Err(e) => {
                            ui.weak(e);
                        }
                        Ok((_, _, n)) => {
                            ui.label(format!("{n} differences now"));
                            let unique = !prior.groups.iter().any(|x| x.name.eq_ignore_ascii_case(&g.name));
                            if !unique {
                                ui.weak("This group name is already used.");
                            }
                            if ui.add_enabled(unique && !g.name.is_empty(), egui::Button::new("Save bank group")).clicked() {
                                let mut file = prior.clone();
                                file.groups.push(g);
                                next = Some(file);
                            }
                        }
                    }
                }
                if let Some(e) = &self.error {
                    ui.label(e);
                }
            });
        });
        if let (Some(file), Ok(prior)) = (next, saved) {
            match file.save(prior, p) {
                Ok(file) => {
                    // A group saved from the selection used the name. A tick did not.
                    if file.groups.len() > prior.groups.len() {
                        self.name.clear();
                    }
                    state.saved = Some(Ok(file));
                    state.stamp = None;
                    state.revision = next_revision();
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        }
        sync
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reader of every editor up to 0.0.12, kept to see what it makes of a newer file.
    fn version_1(bytes: &[u8]) -> Result<Vec<String>, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Group {
            name: String,
            source: Member,
            targets: Vec<Member>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Saved {
            #[serde(rename = "schemaVersion")]
            schema: u32,
            groups: Vec<Group>,
        }
        let saved: Saved = serde_json::from_slice(bytes).map_err(|e| format!("{FILE} · {e}"))?;
        if saved.schema != 1 {
            return Err(format!("Unsupported bank group format {}", saved.schema));
        }
        Ok(saved.groups.into_iter().map(|g| format!("{} from {} to {}", g.name, g.source.1, g.targets.len())).collect())
    }

    #[test]
    fn both_formats_are_read_and_only_a_change_by_the_user_rewrites_an_older_file() {
        let folder = tempfile::tempdir().unwrap();
        let project = Project::create(&folder.path().join("Groups.ltproj"), "Groups", vec![0; 16]).unwrap();
        let path = project.root().join(FILE);
        let old = br#"{"schemaVersion":1,"groups":[{"name":"Approved","source":["p","a"],"targets":[["p","b"]]}]}"#;
        std::fs::write(&path, old).unwrap();
        assert_eq!(version_1(old).unwrap(), ["Approved from a to 1"]);

        // Reading, also again and again as the map list does, leaves the older file as it is.
        let prior = Saved::load(&project).unwrap();
        assert_eq!((prior.schema, prior.groups[0].keep_in_step), (1, false));
        let mut groups = Groups::default();
        groups.reload(&project);
        assert!(groups.kept("p", "a").is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), old);

        // The user ticks the group: now the file is written, in the current format.
        let mut next = prior.clone();
        next.groups[0].keep_in_step = true;
        let saved = next.save(&prior, &project).unwrap();
        let written = std::fs::read(&path).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&written).unwrap();
        assert_eq!((&json["schemaVersion"], &json["groups"][0]["keepInStep"]), (&serde_json::json!(2), &serde_json::json!(true)));
        assert_eq!(Saved::load(&project).unwrap(), saved);
        let mut groups = Groups::default();
        groups.reload(&project);
        let kept = groups.kept("p", "b");
        assert_eq!(
            (kept.len(), kept[0].group.as_str(), kept[0].others.as_slice()),
            (1, "Approved", &[("p".to_string(), "a".to_string())][..])
        );

        // An older editor refuses the newer file whole, ticked or not, so it has nothing to save over it.
        assert!(version_1(&written).unwrap_err().contains("keepInStep"));
        let mut unticked = saved.clone();
        unticked.groups[0].keep_in_step = false;
        assert!(version_1(&serde_json::to_vec(&unticked).unwrap()).is_err());
        assert!(version_1(br#"{"schemaVersion":2,"groups":[]}"#).unwrap_err().contains("Unsupported"));

        // This editor refuses what it cannot hold in the same way, and does not write over it.
        for bad in [
            r#"{"schemaVersion":3,"groups":[]}"#,
            r#"{"schemaVersion":0,"groups":[]}"#,
            r#"{"schemaVersion":1,"groups":[{"name":"A","source":["p","a"],"targets":[["p","b"]],"keepInStep":true}]}"#,
            r#"{"schemaVersion":2,"groups":[{"name":"A","source":["p","a"],"targets":[["p","b"]],"later":1}]}"#,
        ] {
            assert!(Saved::parse(bad.as_bytes()).is_err(), "{bad}");
        }
        let newer = br#"{"schemaVersion":3,"groups":[]}"#;
        std::fs::write(&path, newer).unwrap();
        assert!(saved.clone().save(&saved, &project).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), newer);
    }
}
