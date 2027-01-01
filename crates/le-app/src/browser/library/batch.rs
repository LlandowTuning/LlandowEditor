//! Dry run first. Saved versions are reopened without taking a writer lock.
//! The matching receipt sits beside the exported binary, including for open projects.
use super::{Hit, Progress, runner};
use crate::checksum_ui::ExportChecks;
use crate::services::providers::Providers;
use le_core::preflight::Review;
use le_core::project::{
    Project, fsio,
    receipts::{ChecksumMethodUse, Receipt, checksum_summary},
};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub(super) struct Item {
    pub hit: Hit,
    pub output: PathBuf,
    pub receipt: PathBuf,
    pub problem: Option<String>,
    pub duplicate: bool,
    pub included: bool,
    pub inspection: Option<Inspection>,
}
#[derive(PartialEq)]
pub(super) struct Inspection {
    job: le_core::project::receipts::JobIdentity,
    pub report: Review,
    pub methods: Vec<ChecksumMethodUse>,
    /// Bind the review to the enabled packs, checksum definitions and Original.
    configuration: String,
}

impl Item {
    pub fn clean(&self) -> bool {
        self.problem.is_none()
            && self.inspection.as_ref().is_some_and(|i| {
                i.report.findings.is_empty()
                    && !i.report.coverage.is_some_and(|c| c.uncertain)
                    && checksum_summary(&i.methods) == "verified"
            })
    }
}
pub(super) struct Plan {
    pub items: Vec<Item>,
}
impl Plan {
    pub fn ready(&self) -> bool {
        self.count() > 0 && self.items.iter().filter(|i| i.included).all(|i| i.problem.is_none() && i.inspection.is_some())
    }
    pub fn count(&self) -> usize {
        self.items.iter().filter(|i| i.included).count()
    }
    pub fn select_clean(&mut self) {
        for item in &mut self.items {
            item.included = item.clean();
        }
    }
}

/// The single export suggests its name with the same template code.
fn filename(hit: &Hit, template: &str, n: usize) -> Result<String, String> {
    let parts = crate::project::export_name::Parts {
        project: &hit.project,
        version: Some(&hit.version),
        element: Some(&hit.element_name),
        id: &hit.version_id,
        hash: &hit.hash,
        n,
    };
    crate::project::export_name::file_name(template, &parts)
}

fn existing(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("Cannot inspect {}. {e}", path.display())),
    }
}

pub(super) fn open_saved(hit: &Hit) -> Result<Project, String> {
    let p = Project::open_read_only(&hit.path).map_err(|e| e.to_string())?;
    let version = p.version(&hit.version_id).ok_or("Version no longer exists.")?;
    if p.manifest().project_id != hit.project_id
        || p.manifest().name != hit.project
        || version.name != hit.version
        || !p.manifest().elements.get(hit.element_index).is_some_and(|e| e.element_id == hit.element_id && e.name == hit.element_name)
        || !version.elements.get(&hit.element_id).is_some_and(|e| e.sha256 == hit.hash && e.length == hit.size as u64)
    {
        return Err("Saved version has changed. Search again.".into());
    }
    Ok(p)
}

pub(super) fn preview(hits: Vec<Hit>, folder: &Path, template: &str, progress: &Progress) -> Result<Plan, String> {
    if hits.is_empty() {
        return Err("Select at least one saved version.".into());
    }
    let folder = folder.canonicalize().map_err(|e| format!("Choose an existing destination folder. {e}"))?;
    if !folder.is_dir() || folder.ancestors().any(|d| d.extension().is_some_and(|e| e.eq_ignore_ascii_case("ltproj"))) {
        return Err("Choose an output folder outside project directories.".into());
    }
    let mut items: Vec<Item> = Vec::new();
    let mut outputs = HashMap::<String, usize>::new();
    let mut hashes = HashMap::<String, usize>::new();
    for (i, hit) in hits.into_iter().enumerate() {
        progress.step(i)?;
        let name = filename(&hit, template, i + 1)?;
        let output = folder.join(&name);
        let receipt = folder.join(format!("{name}.receipt.json"));
        let duplicate = if let Some(&j) = hashes.get(&hit.hash) {
            items[j].duplicate = true;
            true
        } else {
            hashes.insert(hit.hash.clone(), i);
            false
        };
        let mut problem = if let Some(&j) = outputs.get(&name.to_lowercase()) {
            items[j].problem = Some("Name collision".into());
            Some("Name collision".into())
        } else {
            outputs.insert(name.to_lowercase(), i);
            if existing(&output)? || existing(&receipt)? { Some("File or receipt already exists".into()) } else { None }
        };
        let inspection = match inspect(&hit) {
            Ok((inspection, _, _)) => Some(inspection),
            Err(error) => {
                problem = Some(error);
                None
            }
        };
        items.push(Item { hit, output, receipt, problem, duplicate, included: true, inspection });
    }
    Ok(Plan { items })
}

fn inspect(h: &Hit) -> Result<(Inspection, Vec<u8>, ExportChecks), String> {
    let mut p = open_saved(h)?;
    if !p.set_active_index(h.element_index) {
        return Err("Missing memory element.".into());
    }
    let bytes = p.rebuild_version(&h.version_id, h.element_index).map_err(|e| e.to_string())?;
    if fsio::sha256_hex(&bytes) != h.hash {
        return Err("Saved version no longer matches the preview.".into());
    }
    let registry = le_services::ServiceRegistry::new();
    let checks = ExportChecks::capture_at(&p, h.element_index, Providers::new(&registry, &Default::default()))?;
    // Reconstruct only referenced memories, from the same immutable version.
    // A second inspection before writing binds the preview to the mirror
    // declarations and every peer hash, even if the first mismatch is unchanged.
    let rules = le_core::preflight::mirrors::Rules::read(&p)?;
    let mut peers = BTreeMap::new();
    let mut hashes = BTreeMap::new();
    let version = p.version(&h.version_id).ok_or("Missing saved version.")?;
    for rule in &rules.rules {
        let Ok(ends) = rule.ranges(&p) else { continue }; // reported as unchecked by preflight
        for (index, _) in ends {
            if index == h.element_index || peers.contains_key(&index) {
                continue;
            }
            let id = &p.manifest().elements[index].element_id;
            let saved = version.elements.get(id).ok_or("Missing saved mirror partner.")?;
            let data = p.rebuild_version(&h.version_id, index).map_err(|e| e.to_string())?;
            if fsio::sha256_hex(&data) != saved.sha256 {
                return Err("Saved mirror partner no longer matches the version.".into());
            }
            hashes.insert(id, &saved.sha256);
            peers.insert(index, data);
        }
    }
    let memory = |i| if i == h.element_index { Some(bytes.as_slice()) } else { peers.get(&i).map(Vec::as_slice) };
    let report = checks.review_images(&p, h.element_index, memory, Ok(&rules))?;
    let methods = checks.verify(&bytes, None);
    let packs: Vec<_> = p.pack_list().filter_map(|(pack, on)| on.then_some(pack)).collect();
    let original = p.original(h.element_index).ok_or("Missing Original.")?;
    let snapshot = serde_json::to_vec(&(checks.settings(), packs, fsio::sha256_hex(original), rules, hashes)).map_err(|e| e.to_string())?;
    let configuration = fsio::sha256_hex(&snapshot);
    Ok((Inspection { job: p.job_identity(), report, methods, configuration }, bytes, checks))
}

fn write_one(item: &Item) -> Result<String, String> {
    let h = &item.hit;
    let (inspection, bytes, checks) = inspect(h)?;
    if item.inspection.as_ref() != Some(&inspection) {
        return Err("The saved project or its preflight results changed. Preview again.".into());
    }
    let io = |e: std::io::Error| e.to_string();
    // Reserve both new files. Never truncate a file that appeared after the dry run.
    let mut out = File::create_new(&item.output).map_err(io)?;
    let mut reserved = false;
    let result = (|| {
        let mut receipt = File::create_new(&item.receipt).map_err(io)?;
        reserved = true;
        out.write_all(&bytes).and_then(|_| out.sync_all()).map_err(io)?;
        let actual = fsio::read_bounded(&item.output, h.size as u64).map_err(io)?;
        if actual != bytes {
            return Err("Readback differs from the saved image.".to_owned());
        }
        let methods = checks.verify(&actual, None);
        let checksums = checksum_summary(&methods);
        let details = Receipt {
            job: inspection.job,
            receipt_id: le_core::maps::new_id(),
            at: fsio::now_utc(),
            file: item.output.display().to_string(),
            format: "Binary".into(),
            base_address: 0,
            element_id: h.element_id.clone(),
            version_id: h.version_id.clone(),
            version_name: h.version.clone(),
            version_sha256: h.hash.clone(),
            unsaved_edits: false,
            image_sha256: h.hash.clone(),
            length: h.size as u64,
            file_sha256: fsio::sha256_hex(&actual),
            checksums: checksums.into(),
            confirmed: true,
            user: crate::project::details::os_user(),
            checksum_methods: methods,
        };
        let mut doc = serde_json::to_value(details).map_err(|e| e.to_string())?;
        doc["projectId"] = h.project_id.clone().into();
        doc["projectName"] = h.project.clone().into();
        doc["elementName"] = h.element_name.clone().into();
        serde_json::to_writer_pretty(&mut receipt, &doc).map_err(|e| e.to_string())?;
        receipt.sync_all().map_err(io)?;
        Ok(format!("Saved · checksums {checksums}"))
    })();
    drop(out);
    if let Err(mut why) = result {
        for path in std::iter::once(&item.output).chain(reserved.then_some(&item.receipt)) {
            if let Err(e) = fs::remove_file(path) {
                why.push_str(&format!(" Could not remove the partial file {}. {e}", path.display()));
            }
        }
        return Err(why);
    }
    result
}

/// Write the reviewed files as a job. Projects are only read, and each one is
/// inspected again when its turn comes (see [`write_one`]).
pub(super) fn write(ctx: &eframe::egui::Context, plan: Plan) -> Result<(), String> {
    if !plan.ready() {
        return Err("Resolve all preview problems first.".into());
    }
    let items = plan.items.into_iter().filter(|item| item.included).collect();
    runner::start(ctx, "Batch export", items, Export)
}

struct Export;

impl runner::Work for Export {
    type Item = Item;

    fn label(&self, item: &Item) -> String {
        item.output.display().to_string()
    }

    fn run(&self, item: &Item, _: Option<&mut Project>) -> Result<String, runner::Refusal> {
        Ok(write_one(item)?)
    }
}
