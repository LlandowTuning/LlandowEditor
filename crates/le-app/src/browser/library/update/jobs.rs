//! The jobs of "Update projects": what each would do to a project, which is the
//! preview and only reads, and what it does when the project's turn comes.

use super::super::runner::{self, Planned, Refusal};
use crate::checksum_ui::ExportChecks;
use crate::services::providers::Providers;
use le_core::index::keys;
use le_core::project::receipts::checksum_summary;
use le_core::project::upkeep::{self, FieldChange, SummaryState};
use le_core::project::{Error, Project, ReadOnlyReason, VERSIONS, attachments::ATTACHMENTS, checksums};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Job {
    Check,
    Checksums,
    Summary,
    Format,
    Tidy,
    // A "Refresh fingerprints" job goes here: a variant, its texts below, what
    // it would do in `look` and what it does in `Step::run`.
}

impl Job {
    /// In the order they are listed and done.
    pub(super) const ALL: &'static [Job] = &[Job::Check, Job::Checksums, Job::Summary, Job::Format, Job::Tidy];

    /// Ticked when the window opens: not the jobs that change a project's own data.
    pub(super) fn starts_ticked(self) -> bool {
        !matches!(self, Job::Format | Job::Tidy)
    }

    /// Beside its tick box.
    pub(super) fn label(self) -> &'static str {
        match self {
            Job::Check => "Check the files",
            Job::Checksums => "Verify checksums",
            Job::Summary => "Refresh list details",
            Job::Format => "Move to the current format",
            Job::Tidy => "Tidy vehicle fields",
        }
    }

    pub(super) fn hint(self) -> &'static str {
        match self {
            Job::Check => {
                "Reads only. Checks that the project opens, that every saved version and linked file matches its recorded SHA-256, and that its side files can be read."
            }
            Job::Checksums => {
                "Reads only. Runs the built-in checksum methods on every saved version of each project that has checksum blocks. Corrects nothing."
            }
            Job::Summary => {
                "Writes a project's summary again where it is missing or out of date. The project list shows its details from the summary."
            }
            Job::Format => {
                "Writes version lists, map packs and linked file lists that an older LlandowEditor saved in the current format. The old files are copied to the project's backups folder first. An older LlandowEditor may not open the project afterwards."
            }
            Job::Tidy => {
                "Removes spaces around field values. Fills an empty vehicle or engine field from the other listed projects with the same full VIN, when all that have a value agree. Notes are left as they are."
            }
        }
    }

    /// Its name at the start of what it says.
    pub(super) fn short(self) -> &'static str {
        match self {
            Job::Check => "Check",
            Job::Checksums => "Checksums",
            Job::Summary => "List details",
            Job::Format => "Format",
            Job::Tidy => "Fields",
        }
    }
}

/// A project to work on, as the list named it.
#[derive(Clone)]
pub(super) struct Listed {
    pub path: PathBuf,
    pub name: String,
}

impl Listed {
    /// The name, with the folder's where that says more.
    fn label(&self) -> String {
        match self.path.file_stem().map(|stem| stem.to_string_lossy()) {
            Some(folder) if folder != self.name.as_str() => format!("{} ({folder})", self.name),
            _ => self.name.clone(),
        }
    }
}

/// How far the preview has read, and the wish to stop it.
#[derive(Default)]
pub(super) struct Progress {
    pub count: AtomicUsize,
    pub stop: AtomicBool,
}

/// What the preview says about one job on one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum What {
    /// There is work to do, and this is it.
    Will(String),
    Nothing(String),
    /// There is work, and it is left alone: why.
    Skip(String),
    Problem(String),
}

pub(super) struct Line {
    pub job: Job,
    pub what: What,
}

/// One project of the preview.
pub(super) struct Row {
    pub listed: Listed,
    /// Why the project could not be read at all.
    pub unreadable: Option<String>,
    pub lines: Vec<Line>,
    /// The work reviewed here, in order; empty when there is none.
    pub steps: Vec<Step>,
    /// The project as it was read, for the steps that change it, or why it
    /// cannot be changed now.
    writable: Result<Planned, String>,
    fields: BTreeMap<String, String>,
    /// Ticked in the preview.
    pub include: bool,
}

/// One job's work on one project, as reviewed.
pub(super) enum Step {
    Check,
    Checksums,
    Summary,
    Format,
    /// The VIN the values were matched on, and the fields to set.
    Tidy {
        vin: String,
        fills: Vec<Fill>,
    },
}

/// One field to set, and the projects its value was copied from.
pub(super) struct Fill {
    key: &'static str,
    new: String,
    donors: Vec<PathBuf>,
}

pub(super) fn count(n: usize, noun: &str) -> String {
    if n == 1 { format!("1 {noun}") } else { format!("{n} {noun}s") }
}

/// Read every project and say what each ticked job would do. Changes nothing.
pub(super) fn plan(listed: Vec<Listed>, jobs: &[Job], progress: &Progress) -> Result<Vec<Row>, String> {
    let mut rows = Vec::with_capacity(listed.len());
    for (i, listed) in listed.into_iter().enumerate() {
        progress.count.store(i, Ordering::Relaxed);
        if progress.stop.load(Ordering::Relaxed) {
            return Err("Stopped.".into());
        }
        rows.push(look(listed, jobs));
    }
    if jobs.contains(&Job::Tidy) {
        tidy_plan(&mut rows);
    }
    for row in &mut rows {
        row.include = row.has_work();
    }
    Ok(rows)
}

fn look(listed: Listed, jobs: &[Job]) -> Row {
    let mut row = Row {
        listed,
        unreadable: None,
        lines: Vec::new(),
        steps: Vec::new(),
        writable: Err(String::new()),
        fields: BTreeMap::new(),
        include: false,
    };
    let p = match Project::open_read_only(&row.listed.path) {
        Ok(p) => p,
        Err(e) => {
            row.unreadable = Some(format!("The project cannot be opened. {e}"));
            // The check then says so in the results as well.
            row.steps.extend(jobs.contains(&Job::Check).then_some(Step::Check));
            return row;
        }
    };
    row.writable = can_change(&p);
    row.fields.clone_from(&p.manifest().properties);
    for &job in jobs {
        let (what, step) = match job {
            Job::Check => {
                let versions = count(p.versions().versions.len(), "saved version");
                (What::Will(format!("Its files and {versions} will be checked.")), Some(Step::Check))
            }
            Job::Checksums => checksums_plan(&p),
            Job::Summary => summary_plan(&p),
            Job::Format => format_plan(&p),
            // Worked out over all the projects together, in `tidy_plan`.
            Job::Tidy => continue,
        };
        row.add(job, what, step);
    }
    row
}

impl Row {
    /// A step that changes the project is left out, with the reason, when the
    /// project cannot be changed now.
    fn add(&mut self, job: Job, what: What, step: Option<Step>) {
        let (what, step) = match (&self.writable, &step) {
            (Err(why), Some(step)) if step.writes() => (What::Skip(why.clone()), None),
            _ => (what, step),
        };
        self.lines.push(Line { job, what });
        self.steps.extend(step);
    }

    /// There is something to say about it in the results: work to do, or work
    /// that is left alone.
    pub(super) fn has_work(&self) -> bool {
        !self.steps.is_empty() || self.lines.iter().any(|line| matches!(line.what, What::Skip(_)))
    }

    /// The jobs whose work is left alone, and the one reason there is for it.
    fn left_alone(&self) -> Option<(Vec<Job>, String)> {
        let why = self.writable.as_ref().err()?;
        let jobs: Vec<Job> = self.lines.iter().filter(|line| matches!(line.what, What::Skip(_))).map(|line| line.job).collect();
        (!jobs.is_empty()).then(|| (jobs, why.clone()))
    }

    /// The row as an item of the job, when it is ticked and has work.
    pub(super) fn into_item(self) -> Option<Item> {
        if !self.include || !self.has_work() {
            return None;
        }
        let left_alone = self.left_alone();
        Some(Item {
            label: self.listed.label(),
            path: self.listed.path,
            planned: self.writable.ok().filter(|_| self.steps.iter().any(Step::writes)),
            steps: self.steps,
            left_alone,
        })
    }
}

/// The project as read, to change it when its turn comes, or why it cannot be
/// changed now. Only looks.
fn can_change(p: &Project) -> Result<Planned, String> {
    match upkeep::has_writer(p.root()) {
        Ok(true) => return Err("The project is open, in this editor or another one.".into()),
        Ok(false) => {}
        Err(e) => return Err(format!("The project cannot be locked for writing. {e}")),
    }
    if let Some(why @ ReadOnlyReason::JournalDamaged { .. }) = &p.report().read_only {
        return Err(format!("The project is read-only: {why}."));
    }
    Planned::of(p)
}

fn checksums_plan(p: &Project) -> (What, Option<Step>) {
    match checksums::load(p.root()) {
        Err(e) => (What::Problem(format!("The checksum settings cannot be read. {e}")), None),
        Ok(file) if file.blocks.is_empty() => (What::Nothing("No checksum blocks are configured.".into()), None),
        Ok(file) => {
            let blocks = count(file.blocks.len(), "checksum block");
            let versions = count(p.versions().versions.len(), "saved version");
            (What::Will(format!("{blocks} will be verified on {versions}.")), Some(Step::Checksums))
        }
    }
}

fn summary_plan(p: &Project) -> (What, Option<Step>) {
    match p.summary_state() {
        Err(e) => (What::Problem(format!("The summary cannot be used. {e}")), None),
        Ok(SummaryState::Current) => (What::Nothing("The summary is up to date.".into()), None),
        Ok(SummaryState::Missing) => (What::Will("There is no readable summary: it will be written.".into()), Some(Step::Summary)),
        Ok(SummaryState::Stale) => (What::Will("The summary is out of date: it will be written again.".into()), Some(Step::Summary)),
    }
}

fn format_plan(p: &Project) -> (What, Option<Step>) {
    let older = match p.older_format_files() {
        Ok(older) => older,
        Err(e) => return (What::Problem(format!("The format cannot be told. {e}")), None),
    };
    if older.is_empty() {
        return (What::Nothing("Already in the current format.".into()), None);
    }
    let mut parts = Vec::new();
    let mut packs = 0;
    for f in &older {
        match f.file.as_str() {
            VERSIONS => parts.push(format!("the version list (format {} to {})", f.found, f.current)),
            ATTACHMENTS => parts.push(format!("the linked file list (format {} to {})", f.found, f.current)),
            _ => packs += 1,
        }
    }
    if packs > 0 {
        parts.push(format!("{} (to format {})", count(packs, "map pack"), le_core::maps::PACK_SCHEMA_VERSION));
    }
    let text = format!("Will be written again: {}. The old files are copied to the project's backups folder first.", parts.join(", "));
    (What::Will(text), Some(Step::Format))
}

/// What tidying would change in each readable project, from the fields of them
/// all: a line for each field.
fn tidy_plan(rows: &mut [Row]) {
    let readable: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].unreadable.is_none()).collect();
    let all = upkeep::tidy_fields(&readable.iter().map(|&i| &rows[i].fields).collect::<Vec<_>>());
    for (&i, changes) in readable.iter().zip(all) {
        let line = |what| Line { job: Job::Tidy, what };
        if changes.is_empty() {
            rows[i].lines.push(line(What::Nothing("Nothing to tidy.".into())));
            continue;
        }
        if let Err(why) = &rows[i].writable {
            let skip = What::Skip(why.clone());
            rows[i].lines.push(line(skip));
            continue;
        }
        let said: Vec<Line> = changes.iter().map(|c| line(What::Will(describe(c, |j| rows[readable[j]].listed.name.as_str())))).collect();
        let fills = changes
            .into_iter()
            .map(|c| Fill { key: c.key, new: c.new, donors: c.donors.iter().map(|&j| rows[readable[j]].listed.path.clone()).collect() })
            .collect();
        let vin = rows[i].fields.get(keys::VIN).map(|v| v.trim().to_owned()).unwrap_or_default();
        rows[i].lines.extend(said);
        rows[i].steps.push(Step::Tidy { vin, fills });
    }
}

/// The field with its old and new value, and where a new value comes from.
fn describe<'a>(change: &FieldChange, name_of: impl Fn(usize) -> &'a str) -> String {
    let label = keys::all().find(|(key, _)| *key == change.key).map_or(change.key, |(_, label)| label);
    let Some(&first) = change.donors.first() else {
        return format!("{label}: \"{}\" → \"{}\"", change.old, change.new);
    };
    let from = match change.donors.len() {
        1 => name_of(first).to_owned(),
        n => format!("{} and {} more", name_of(first), n - 1),
    };
    format!("{label}: empty → \"{}\", as in {from}", change.new)
}

impl Step {
    fn job(&self) -> Job {
        match self {
            Step::Check => Job::Check,
            Step::Checksums => Job::Checksums,
            Step::Summary => Job::Summary,
            Step::Format => Job::Format,
            Step::Tidy { .. } => Job::Tidy,
        }
    }

    /// It changes the project: the project must be closed, and as it was previewed.
    fn writes(&self) -> bool {
        !matches!(self, Step::Check | Step::Checksums)
    }

    /// Not started on a project in which this run has found a problem. The
    /// summary is written by opening the project, so it is not held back.
    fn held_back_by_a_problem(&self) -> bool {
        self.writes() && !matches!(self, Step::Summary)
    }

    /// Do it and say what was done, or what is wrong.
    fn run(&self, p: &mut Project) -> Result<String, String> {
        match self {
            Step::Check => {
                let found = p.check_stored();
                if found.is_empty() { Ok("nothing wrong found".into()) } else { Err(found.join(" ")) }
            }
            Step::Checksums => verify_checksums(p),
            // Opening the project to change it has written the summary.
            Step::Summary => match p.summary_state() {
                Ok(SummaryState::Current) => Ok("refreshed".into()),
                Ok(_) => Err("the summary could not be written again".into()),
                Err(e) => Err(e.to_string()),
            },
            Step::Format => match p.move_to_current_format() {
                Ok(Some(backup)) => {
                    let shown = backup.strip_prefix(p.root()).unwrap_or(&backup).display().to_string().replace('\\', "/");
                    Ok(format!("moved, the old files are in {shown}"))
                }
                Ok(None) => Ok("already current".into()),
                // These say for themselves what was and was not changed.
                Err(Error::Migration(why)) => Err(why),
                Err(e) => Err(format!("not moved, and no project file was changed. {e}")),
            },
            Step::Tidy { vin, fills } => tidy(p, vin, fills),
        }
    }
}

/// The built-in methods on every saved version, for each memory with blocks.
fn verify_checksums(p: &Project) -> Result<String, String> {
    let registry = le_services::ServiceRegistry::new();
    let elements = p.manifest().elements.len();
    let (mut verified, mut unchecked, mut failed) = (0, 0, Vec::new());
    for index in 0..elements {
        let checks = ExportChecks::capture_at(p, index, Providers::new(&registry, &Default::default()))?;
        if !checks.has_blocks() {
            continue;
        }
        for version in &p.versions().versions {
            let name = match elements {
                1 => version.name.clone(),
                _ => format!("{} · {}", version.name, p.manifest().elements[index].name),
            };
            let bytes = p.rebuild_version(&version.version_id, index).map_err(|e| format!("\"{name}\" cannot be rebuilt. {e}"))?;
            let methods = checks.verify(&bytes, None);
            match checksum_summary(&methods) {
                "verified" => verified += 1,
                "failed" => {
                    let blocks: Vec<&str> = methods.iter().filter(|m| m.state.starts_with("failed")).map(|m| m.block.as_str()).collect();
                    failed.push(format!("{name} ({})", blocks.join(", ")));
                }
                _ => unchecked += 1,
            }
        }
    }
    let images = verified + unchecked + failed.len();
    if images == 0 {
        return Ok("no checksum blocks are configured".into());
    }
    let mut text = format!("{verified} of {} verified", count(images, "saved image"));
    if unchecked > 0 {
        text.push_str(&format!(", {unchecked} not checked by the built-in methods"));
    }
    if failed.is_empty() {
        return Ok(text);
    }
    // Name the first few: one wrong block usually fails in every version.
    let more = failed.len().saturating_sub(5);
    failed.truncate(5);
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    Err(format!("{text}, the stored checksum differs in {}{more}", failed.join(", ")))
}

fn tidy(p: &mut Project, vin: &str, fills: &[Fill]) -> Result<String, String> {
    let stored = |fields: &BTreeMap<String, String>, key: &str| fields.get(key).map(|v| v.trim().to_owned()).unwrap_or_default();
    let mut values = BTreeMap::new();
    for fill in fills {
        // A value is copied only while every project it came from still has it, for the same VIN.
        let fresh = fill.donors.iter().all(|donor| {
            upkeep::stored_properties(donor)
                .is_ok_and(|now| stored(&now, keys::VIN).eq_ignore_ascii_case(vin) && stored(&now, fill.key) == fill.new)
        });
        if fresh {
            values.insert(fill.key.to_owned(), fill.new.clone());
        }
    }
    let left = fills.len() - values.len();
    if !values.is_empty() {
        p.set_properties(&values).map_err(|e| format!("the fields were not saved. {e}"))?;
    }
    let done = format!("{} tidied", count(values.len(), "field"));
    Ok(match left {
        0 => done,
        _ => format!("{done}, {left} left as found because the project the value came from has changed"),
    })
}

/// A reviewed project of the job.
pub(super) struct Item {
    label: String,
    path: PathBuf,
    /// `Some` when a step changes the project.
    planned: Option<Planned>,
    steps: Vec<Step>,
    /// The jobs the preview left out because the project could not be changed,
    /// and why: the results say so too.
    left_alone: Option<(Vec<Job>, String)>,
}

/// The work of "Update projects" for the job runner.
pub(super) struct Updating;

impl runner::Work for Updating {
    type Item = Item;

    fn label(&self, item: &Item) -> String {
        item.label.clone()
    }

    fn project<'a>(&self, item: &'a Item) -> Option<&'a Planned> {
        item.planned.as_ref()
    }

    fn run(&self, item: &Item, project: Option<&mut Project>) -> Result<String, Refusal> {
        // Nothing but work that was left alone: the project is not opened at all.
        if let (true, Some((_, why))) = (item.steps.is_empty(), &item.left_alone) {
            return Err(Refusal::Skipped(why.clone()));
        }
        // Steps that only read do not take the project from an editor that has it open.
        let mut read;
        let p = match project {
            Some(p) => p,
            None => {
                read = Project::open_read_only(&item.path).map_err(|e| Refusal::Failed(format!("The project cannot be opened. {e}")))?;
                &mut read
            }
        };
        let mut said = Vec::new();
        let mut problem = false;
        for step in &item.steps {
            let name = step.job().short();
            if problem && step.held_back_by_a_problem() {
                said.push(format!("{name}: not done, because of the problem found"));
                continue;
            }
            match step.run(p) {
                Ok(what) => said.push(format!("{name}: {what}")),
                Err(why) => {
                    problem = true;
                    said.push(format!("{name}: {why}"));
                }
            }
        }
        if let Some((jobs, why)) = &item.left_alone {
            let names: Vec<&str> = jobs.iter().map(|job| job.short()).collect();
            said.push(format!("{}: not done. {why}", names.join(", ")));
        }
        let text = said.join(" · ");
        if problem { Err(Refusal::Failed(text)) } else { Ok(text) }
    }
}
