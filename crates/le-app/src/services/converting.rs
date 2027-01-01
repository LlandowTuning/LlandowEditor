//! Review project and version images from a registered converter or an
//! account job. Verify companion definitions against the chosen Original.
mod batch;
mod confirm;
#[cfg(test)]
pub(crate) mod fake;
mod folder;
mod native;
mod ols;
pub(crate) use batch::{OlsImport, Wish, ols_service};
pub(crate) use confirm::{Answer, Confirm, Rights, What};
#[cfg(windows)]
pub(crate) use folder::{PATH_LIMIT, Place};
pub(crate) use folder::{place, remove_empty, reserve, safe_folder};
mod providers;
use super::hosted_import;
use crate::app::background::Background;
use crate::project::chips;
use eframe::egui;
use le_core::{
    formats::FileFormat,
    ltdef,
    project::{Project, VersionProps, fsio},
    provenance::Conversion,
};
use le_services::{
    ServiceRegistry, Services,
    project_import::{Format, Image, Input, NativeSelection, Proposal, Request},
};
use le_ui::dialog;
pub(crate) use providers::Registered;
use providers::{Converter, basename};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub const NEED_SERVICE: &str = "No ready file converter recognises these inputs. Enable a compatible plugin under Plugins.";
pub(crate) const NEED_NATIVE: &str = "This file needs an extension that supplies a native WinOLS project.";

/// The name of the account service, as the screens show it.
pub(crate) fn provider_name() -> String {
    hosted_import::converter("").name
}

struct Converted {
    proposal: Proposal,
    titles: Vec<String>,
    chips: Option<le_core::formats::chips::ChipLayout>,
}

type NativeReply = Result<(Proposal, native::Delivered), String>;

pub enum Purpose {
    New { root: PathBuf, destination: Option<PathBuf>, chips: Option<chips::Source> },
    Version { root: PathBuf, project: String, parent: String },
}

pub struct Incoming {
    paths: Vec<PathBuf>,
    purpose: Purpose,
    request: Request,
    stop: Arc<AtomicBool>,
    running: Option<Background<Result<Converted, String>>>,
    probe: Option<Background<Vec<Registered>>>,
    routes: Vec<Registered>,
    registered: Option<Registered>,
    account: bool,
    /// Every input can be read by the editor's own image reader.
    readable: bool,
    /// The upload or local read started without a click, so a result that
    /// needs no choice continues without one too.
    automatic: bool,
    titles: Vec<String>,
    building: Option<Background<NativeReply>>,
    delivered: Option<native::Delivered>,
    proposal: Option<Proposal>,
    selected: Option<usize>,
    include: Vec<bool>,
    maps: bool,
    reviewed: bool,
    map_target: Option<usize>,
    local: Option<LocalDefinition>,
    local_notes: Vec<String>,
}

/// Keep the reviewed snapshot even if a file is changed or removed while
/// the image is being converted. No part of this travels with the request.
struct LocalDefinition {
    path: PathBuf,
    path_key: String,
    bytes: Arc<Vec<u8>>,
}

impl LocalDefinition {
    fn read(&self, element: &str, original: &[u8]) -> Result<ltdef::Read, String> {
        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
        let target = map_target(element, original);
        let mut read = hosted_import::read_local(&self.bytes, &name, &target, original).map_err(|e| format!("{name} — {e}"))?;
        let pack = &mut read.imported.pack;
        if pack.maps.is_empty()
            && pack.patches.is_empty()
            && pack.symbols.is_empty()
            && pack.fault_tables.is_empty()
            && pack.value_tables.is_empty()
        {
            return Err(format!("{name} has no definitions that fit the selected Original."));
        }
        pack.owner = Some(hosted_import::file_owner(&self.path_key, element, &target.sha256));
        Ok(read)
    }

    fn review(&self, element: &str, original: &[u8]) -> Result<Vec<String>, String> {
        let read = self.read(element, original)?;
        let maps = read.imported;
        let pack = maps.pack;
        let sections = [
            (pack.maps.len(), "map", "maps"),
            (pack.symbols.len(), "symbol", "symbols"),
            (pack.value_tables.len(), "value table", "value tables"),
            (pack.fault_tables.len(), "fault table", "fault tables"),
            (pack.patches.len(), "patch", "patches"),
        ]
        .into_iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| format!("{n} {}", if n == 1 { one } else { many }))
        .collect::<Vec<_>>();
        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
        let mut notes = vec![format!("Local LTDef · {name} · {}", sections.join(", "))];
        notes.push(match read.placement.fit {
            ltdef::Fit::Same => "The definition matches the Original’s SHA-256.".into(),
            ltdef::Fit::Fits if read.target.checks.is_empty() => "The definition fits the Original by length only.".into(),
            ltdef::Fit::Fits => "The Original matches the length and byte checks in the definition.".into(),
            ltdef::Fit::Different(_) => return Err("The definition does not match the selected Original.".into()),
        });
        notes.extend(read.notes);
        notes.extend(maps.skipped.into_iter().map(|(name, reason)| format!("Skipped {name} — {reason}")));
        notes.extend(maps.losses.into_iter().map(|(what, count)| format!("Loss — {what} ({count})")));
        Ok(notes)
    }

    fn apply(&self, project: &mut Project, original: &[u8]) -> Result<(), String> {
        // The project gets its final element ID only when the user creates it.
        let pack = self.read(&project.active_element().element_id, original)?.imported.pack;
        let id = pack.pack_id.clone();
        project.save_pack(pack).map_err(|e| e.to_string())?;
        project.keep_map_list_bytes(&self.path, &id, &self.bytes).map_err(|e| e.to_string())?;
        Ok(())
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn file_input(path: &Path, format: Format, remaining: usize) -> Result<Input, String> {
    let limit = match format {
        Format::Ltdef => le_core::limits::MAX_DEFINITION_BYTES as usize,
        Format::Ols => remaining.min(le_core::limits::MAX_OLS_BYTES as usize),
        _ => remaining.min(le_core::limits::MAX_ELEMENT_BYTES),
    };
    let bytes = fsio::read_bounded(path, limit as u64).map_err(|e| format!("{} — {e}", path.display()))?;
    if bytes.is_empty() {
        return Err("An import file is empty.".into());
    }
    Ok(Input { bytes: Arc::new(bytes), format })
}

fn format(path: &Path) -> Result<Format, String> {
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    Ok(match ext.as_str(){
        "ols"=>Format::Ols,
        "hexdump"=>Format::Hexdump,
        "hex"|"ihex"=>Format::Hex,
        "s19"|"s28"|"s37"|"srec"|"mot"=>Format::Srec,
        "bin"|"ori"|"mod"|"img"|"rom"=>Format::Bin,
        "csv"=>Format::Csv,
        "ltdef"=>Format::Ltdef,
        _=>return Err("Choose a raw image (.bin, .ori, .mod, .rom, .img), Intel HEX, Motorola S-record, .hexdump or supported .ols project. Use Open a flash container for other containers.".into()),
    })
}

impl Incoming {
    #[cfg(test)]
    pub(crate) fn ready(&self) -> bool {
        self.proposal.is_some()
    }

    pub fn files(mut paths: Vec<PathBuf>, mut purpose: Purpose, project: Option<&Project>) -> Result<Self, String> {
        if paths.is_empty() || paths.len() > 12 {
            return Err("Choose between one and twelve files.".into());
        }
        let mut inputs: Vec<Input> = Vec::new();
        let mut local = None;
        let mut element = "image".to_string();
        let mut order = None;
        let mut known_suffixes = true;
        let mut readable = true;
        match &mut purpose {
            Purpose::New { chips: Some(source), .. } => {
                order = Some(source.layout.order);
                if paths.len() != 1 || [&paths[0], &source.high].iter().any(|path| format(path) == Ok(Format::Ols)) {
                    return Err("Choose two chip dumps.".into());
                }
                source.layout.size()?;
                let [low, high] = std::mem::take(&mut source.data);
                if low.len() != source.layout.low_len || high.len() != source.layout.high_len {
                    return Err("The chip sizes do not match the selected layout.".into());
                }
                if hosted_import::is_native(&paths[0], &low) || hosted_import::is_native(&source.high, &high) {
                    return Err("Choose raw chip data for LOW and HIGH.".into());
                }
                inputs.push(Input { bytes: Arc::new(low), format: Format::Low });
                inputs.push(Input { bytes: Arc::new(high), format: Format::High });
                paths.push(source.high.clone());
            }
            _ => {
                paths.sort_by_key(|p| matches!(format(p), Ok(Format::Csv | Format::Ltdef)));
                let mut remaining = if paths.len() == 1 && format(&paths[0]) == Ok(Format::Ols) {
                    le_core::limits::MAX_OLS_BYTES as usize
                } else {
                    128 << 20
                };
                for path in std::mem::take(&mut paths) {
                    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
                    let suffix = format(&path).ok();
                    // A plugin's own suffix must never opt the file into an account job.
                    known_suffixes &= suffix.is_some();
                    let mut file = file_input(&canonical, suffix.unwrap_or(Format::Bin), remaining)?;
                    if file.format != Format::Ols && hosted_import::is_native(&path, &file.bytes) {
                        if !matches!(&purpose, Purpose::New { .. }) || local.is_some() {
                            return Err("Choose one LTDef alongside the Original for a new project.".into());
                        }
                        local = Some(LocalDefinition {
                            path,
                            path_key: fsio::sha256_hex(canonical.as_os_str().as_encoded_bytes()),
                            bytes: file.bytes,
                        });
                        continue;
                    }
                    // Detect again on the bytes we will actually import. This covers the
                    // picker as well as drops, and keeps text records under a raw name
                    // from becoming a project full of ASCII. A declared record format
                    // still goes through its parser if the content is malformed.
                    if matches!(file.format, Format::Bin | Format::Hex | Format::Srec) {
                        file.format = match crate::project::drop_in::detect_image(&file.bytes) {
                            FileFormat::IntelHex => Format::Hex,
                            FileFormat::SRecord => Format::Srec,
                            FileFormat::Binary => file.format,
                        };
                        readable &= suffix.is_some() || file.format != Format::Bin;
                    }
                    remaining -= file.bytes.len();
                    inputs.push(file);
                    paths.push(path);
                }
                if inputs.is_empty()
                    || local.is_some() && inputs.iter().any(|i| matches!(i.format, Format::Ols | Format::Csv))
                    || inputs.iter().any(|i| i.format == Format::Ols) && inputs.len() != 1
                    || inputs[0].format == Format::Csv
                    || inputs.iter().filter(|i| i.format == Format::Csv).count() > 1
                    || matches!(&purpose, Purpose::Version { .. }) && inputs.len() != 1
                {
                    return Err(
                        "Choose an image or a group of raw versions and one LTDef. Use Import map list for an existing project.".into()
                    );
                }
                if let Purpose::Version { parent, .. } = &purpose {
                    let p = project.filter(|p| p.is_writable()).ok_or("Open a writable project first.")?;
                    element = p.active_element().element_id.clone();
                    let bytes = p.version_bytes(parent, p.active_index()).map_err(|e| e.to_string())?;
                    if inputs[0].format != Format::Bin || inputs[0].bytes.len() != bytes.len() {
                        inputs.push(Input { format: Format::Parent, bytes });
                    }
                }
            }
        }
        // An enabled extension handles its files without asking for permission.
        let mut request = Request { inputs, element, order, retain_inputs: true, responsibility_accepted: true };
        let account = known_suffixes && request.check().is_ok();
        readable &= request
            .inputs
            .iter()
            .all(|i| matches!(i.format, Format::Bin | Format::Hex | Format::Srec | Format::Low | Format::High | Format::Parent));
        request.retain_inputs = false;
        Ok(Self {
            paths,
            purpose,
            request,
            stop: Default::default(),
            running: None,
            probe: None,
            routes: vec![],
            registered: None,
            account,
            readable,
            automatic: false,
            titles: vec![],
            building: None,
            delivered: None,
            proposal: None,
            selected: None,
            include: vec![],
            maps: false,
            reviewed: false,
            map_target: None,
            local,
            local_notes: Vec::new(),
        })
    }

    fn current(&self, project: Option<&Project>) -> bool {
        match &self.purpose {
            Purpose::Version { root, project: id, parent } => project.is_some_and(|p| {
                p.is_writable()
                    && p.root() == root
                    && p.manifest().project_id == *id
                    && p.active_element().element_id == self.request.element
                    && p.versions().working_base_version_id == *parent
            }),
            _ => true,
        }
    }

    pub fn discover(&mut self, registry: &ServiceRegistry, services: Option<Services>, ctx: &egui::Context) -> Result<(), String> {
        self.account &= services.is_some();
        // Never probe an OLS file with a general converter, even when signed out.
        if self.request.inputs[0].format == Format::Ols {
            if !self.account || !services.is_some_and(|s| s.supports_native_project(Format::Ols)) {
                return Err(NEED_NATIVE.into());
            }
            return Ok(());
        }
        if registry.file_converters().is_empty() {
            if !self.account && self.readable {
                self.registered = Some(Registered::built_in());
            }
            return if self.account || self.readable { Ok(()) } else { Err(NEED_SERVICE.into()) };
        }
        let (registry, stop) = (registry.clone(), self.stop.clone());
        let request = self.request.clone();
        let names = self.paths.iter().map(|p| basename(p)).collect::<Vec<_>>();
        self.probe = Some(Background::spawn(ctx, "file-import-probe", move || providers::discover(&registry, &request, &names, &stop)));
        Ok(())
    }

    pub fn account_only(&self) -> bool {
        self.probe.is_none() && self.registered.is_none()
    }

    fn available(&self, registry: &ServiceRegistry, online: bool) -> bool {
        self.registered.as_ref().map_or(self.account && online, |p| p.available(registry))
    }

    fn image_title(&self, img: &Image, n: usize) -> String {
        let file = image_name(&self.paths, img, n);
        self.titles.get(n).map_or_else(|| file.clone(), |name| format!("{file} · {name}"))
    }

    fn default_children(proposal: &Proposal, keep_history: bool) -> Vec<bool> {
        proposal
            .images
            .iter()
            .enumerate()
            .map(|(i, img)| keep_history && i != 0 && img.bytes.len() == proposal.images[0].bytes.len())
            .collect()
    }

    fn selected_children(&self, original: usize) -> Vec<usize> {
        self.include.iter().enumerate().filter_map(|(i, &include)| (i != original && include).then_some(i)).collect()
    }

    fn history_error(&self, proposal: &Proposal) -> Option<String> {
        if proposal.history.is_empty() {
            return None;
        }
        let original = self.selected?;
        NativeSelection {
            request: &self.request,
            proposal,
            original,
            children: &self.selected_children(original),
            include_maps: self.maps,
            name: &basename(&self.paths[0]),
        }
        .version_plan()
        .err()
    }

    fn build_native(&mut self, services: Services, ctx: &egui::Context) -> Result<(), String> {
        let original = self.selected.ok_or("Choose an Original.")?;
        let children = self.selected_children(original);
        let include_maps = self.maps;
        let proposal = self.proposal.take().ok_or("No reviewed images.")?;
        let (request, stop) = (self.request.clone(), self.stop.clone());
        let name = basename(&self.paths[0]);
        // The flag is set only when this import is dropped, with the job: its answer is then thrown away.
        self.building = Some(Background::spawn(ctx, "native-project", move || {
            if stop.load(Ordering::Acquire) {
                return Err(String::new());
            }
            let selected =
                NativeSelection { request: &request, proposal: &proposal, original, children: &children, include_maps, name: &name };
            let result =
                selected.version_plan().and_then(|_| services.native_project(&selected)).and_then(|p| native::validate(p, &selected));
            result.map(|p| (proposal, p))
        }));
        Ok(())
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        services: Option<Services>,
        project: Option<&Project>,
        registry: &ServiceRegistry,
    ) -> Result<bool, String> {
        if !self.current(project) {
            return Err("The project, version or memory element changed. Choose the files again.".into());
        }
        self.account &= services.is_some();
        if let Some(rx) = &self.probe {
            match rx.poll() {
                Some(Ok(found)) => {
                    self.probe = None;
                    self.routes = found.into_iter().filter(|p| p.available(registry)).collect();
                    if self.readable {
                        self.routes.push(Registered::built_in());
                    }
                    if !self.account {
                        self.registered = self.routes.first().cloned()
                    }
                }
                None => ctx.request_repaint_after(std::time::Duration::from_millis(40)),
                Some(Err(failed)) => return Err(failed.message("Checking file converters failed.")),
            }
        }
        if self.probe.is_none() && !self.available(registry, services.is_some()) {
            return Err(NEED_SERVICE.into());
        }
        if let Some(rx) = &self.building {
            match rx.answer("The extension did not return a native project.") {
                Some(result) => {
                    let (proposal, package) = result?;
                    self.delivered = Some(package);
                    self.proposal = Some(proposal);
                    self.building = None;
                    return Ok(true);
                }
                None => ctx.request_repaint_after(std::time::Duration::from_millis(40)),
            }
        }
        if let Some(rx) = &self.running {
            match rx.answer("The import stopped without a result.") {
                None => {}
                Some(answer) => {
                    self.running = None;
                    let Converted { mut proposal, titles, chips } = answer?;
                    self.titles =
                        if proposal.history.is_empty() { titles } else { proposal.history.iter().map(|v| v.name.clone()).collect() };
                    if let (Some(layout), Purpose::New { chips: Some(pair), .. }) = (chips, &mut self.purpose) {
                        pair.layout = layout;
                    }
                    if let Some(local) = &self.local {
                        let original = proposal.images.first().ok_or("No target for the definition.")?;
                        // Raw originals were checked before upload. A hex or S-record
                        // image is available only after the service decodes its layout.
                        if self.registered.is_some() || self.request.inputs[0].format != Format::Bin {
                            self.local_notes = local.review(&self.request.element, &original.bytes)?;
                        }
                    } else if let Some(bytes) = &proposal.definition {
                        let original = proposal.images.first().ok_or("No target for the definition.")?;
                        let (maps, notes) = read_maps(bytes, &self.request.element, &original.bytes)?;
                        proposal.notes.extend(notes);
                        proposal.notes.push(format!("{} recovered maps for the first image.", maps.pack.maps.len()));
                        if let Some(source) = &maps.pack.source {
                            // The original pack keeps the complete report. Avoid
                            // copying and laying out thousands of rows every frame.
                            const PREVIEW: usize = 64;
                            if source.losses.len() > PREVIEW || source.skipped.len() > PREVIEW {
                                proposal.notes.push(format!(
                                    "{} conversion notes and {} skipped records. Showing up to {PREVIEW} of each. The imported pack keeps the full report.",
                                    source.losses.len(),
                                    source.skipped.len()
                                ));
                            }
                            proposal.notes.extend(source.losses.iter().take(PREVIEW).map(|s| format!("Loss — {} ({})", s.what, s.count)));
                            proposal
                                .notes
                                .extend(source.skipped.iter().take(PREVIEW).map(|s| format!("Skipped {} — {}", s.name, s.reason)));
                        }
                    } else if self.request.inputs.last().is_some_and(|i| i.format == Format::Csv) {
                        proposal.notes.push("The selected CSV supplied no definitions. Continuing creates an image-only project.".into());
                    }
                    let keep_history = !proposal.history.is_empty() && matches!(self.purpose, Purpose::New { .. });
                    self.include = Self::default_children(&proposal, keep_history);
                    self.maps = keep_history && proposal.definition.is_some();
                    self.selected = (keep_history || proposal.images.len() == 1 || self.map_target.is_some()).then_some(0);
                    self.proposal = Some(proposal);
                }
            }
        }
        let choose_target = self.request.inputs.iter().filter(|i| !matches!(i.format, Format::Csv | Format::Parent)).count() > 1
            && (self.local.is_some() || self.request.inputs.last().is_some_and(|file| file.format == Format::Csv));
        let review_required = self.proposal.as_ref().is_some_and(|out| {
            !out.notes.is_empty()
                || out.images.len() > 1
                || !self.local_notes.is_empty()
                || !out.history.is_empty()
                || !out.project_comment.is_empty()
        });
        // No plugin could read the files and nothing needs choosing first: the
        // account extension processes them, or the editor reads them itself.
        // Neither needs a click. A single new-project image also continues
        // to the New project screen on its own.
        let single = matches!(&self.purpose, Purpose::New { destination: None, chips: None, .. })
            && self.local.is_none()
            && self.request.inputs.len() == 1;
        // A plugin receives the file only after a click, so any plugin route keeps the choice open.
        let plugins = self.routes.iter().any(|r| !r.is_built_in());
        let one_route =
            !plugins && (self.account && self.registered.is_none() || self.registered.as_ref().is_some_and(Registered::is_built_in));
        let start = one_route
            && !choose_target
            && !self.automatic
            && self.proposal.is_none()
            && self.running.is_none()
            && self.probe.is_none()
            && self.building.is_none();
        let finish = self.automatic
            && single
            && !review_required
            && self.proposal.as_ref().is_some_and(|out| out.images.len() == 1 && self.history_error(out).is_none())
            && self.selected.is_some();
        let mut send = false;
        let mut proceed = false;
        let mut cancel = false;
        let modal = dialog::modal(ctx, egui::Id::unique(("file-import",ctx.viewport_id()))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width()-56.).clamp(240.,620.));
            ui.heading(if self.request.inputs[0].format==Format::Ols {"Import WinOLS project"} else if matches!(&self.purpose,Purpose::New{..}) {"Import project"} else {"Import version"});
            let height=(ctx.content_rect().height()-230.).clamp(96.,490.);
            egui::ScrollArea::vertical().max_height(height).show(ui,|ui|{
                if self.probe.is_some() || self.building.is_some() {
                    ui.spinner();
                    ui.label("Processing file…");
                } else if let Some(out)=&self.proposal{
                    if let Some(route)=&self.registered {ui.label(route.label());}
                    let new=matches!(self.purpose,Purpose::New{..});
                    if !out.project_comment.is_empty() {
                        let label = if new { "Project comment" } else { "Source project comment (view only)" };
                        ui.collapsing(label, |ui| ui.label(&out.project_comment));
                    }
                    if out.images.len()>1{
                        ui.strong(if !new {
                            "Choose the image to import as a version."
                        } else if out.history.is_empty() {
                            "Choose the Original, then select its child versions."
                        } else {
                            "Keep the version tree or choose a single version as Original."
                        });
                    }
                    for (n,img) in out.images.iter().enumerate(){
                        let desc=self.image_title(img,n);
                        let duplicate=out.images[..n].iter().position(|x|x.sha256==img.sha256);
                        if ui.radio_value(&mut self.selected,Some(n),format!("{desc} · {} bytes · {}",img.bytes.len(),&img.sha256[..12])).changed(){
                            let keep_history = new && !out.history.is_empty() && n == 0;
                            self.include = Self::default_children(out, keep_history);
                            self.maps = keep_history && out.definition.is_some();
                            self.reviewed=false;
                        }
                        if let Some(dates) = out.version_dates.get(n) {
                            let at = |seconds: u32| crate::project::versions::full_time(&fsio::format_utc(i64::from(seconds)));
                            ui.weak(format!("Created {} · Changed {}", at(dates.created), at(dates.changed)));
                        }
                        if let Some(entry) = out.history.get(n).filter(|v| !v.comment.trim().is_empty()) {
                            ui.push_id(("version-comment", n), |ui| {
                                ui.collapsing(format!("Comment for {}", entry.name), |ui| ui.label(&entry.comment));
                            });
                        }
                        if let Some(d)=duplicate{ui.weak(format!("Identical to image {}.",d+1));}
                        if let Some(layout)=&img.layout{
                            ui.weak(format!("{} at 0x{:X}, {} blocks, {} gaps filled with FF",layout.format().label(),layout.base_address,layout.blocks.len(),layout.gaps().len()));
                        }
                        if new && let Some(base)=self.selected && base!=n && (out.history.is_empty() || base == 0) {
                            if img.bytes.len()==out.images[base].bytes.len(){
                                let label = if let Some(entry) = out.history.get(n) {
                                    match entry.parent {
                                        Some(parent) => format!("Include {} under {}", entry.name, out.history[parent].name),
                                        None => format!("Include {} at top level", entry.name),
                                    }
                                } else {
                                    format!("Add {desc} as a child")
                                };
                                if ui.checkbox(&mut self.include[n], label).changed() && !out.history.is_empty() {
                                    self.reviewed = false;
                                }
                            }else{ui.weak("Unmatched length. This image will be omitted.");}
                        }
                    }
                    if self.local.is_some() || out.definition.is_some(){
                        if new && self.selected==Some(0){
                            let label = if self.local.is_some() { "Include the local LTDef in this new project" }
                                else { "Include the recovered map list in this new project" };
                            if ui.checkbox(&mut self.maps,label).changed() && !out.history.is_empty() {
                                self.reviewed = false;
                            }
                            for note in &self.local_notes { ui.label(note); }
                        }
                        else{ui.label("Map list omitted. It belongs to the first image of a new project.");}
                    }
                    for (key,val) in &out.metadata{ui.label(format!("{key} · {val}"));}
                    for note in &out.notes{ui.label(note);}
                }else if self.running.is_some(){
                    ui.spinner(); ui.label("Processing file…");
                }else{
                    if self.routes.len()+usize::from(self.account)>1 {
                        ui.label("Converter");
                        if self.account { ui.radio_value(&mut self.registered,None,"Llandow Tuning"); }
                        for provider in &self.routes {
                            if provider.available(registry) {
                                ui.radio_value(&mut self.registered,Some(provider.clone()),provider.label());
                            }
                        }
                        ui.separator();
                    }else if let Some(provider)=&self.registered {ui.label(provider.label());}
                    if choose_target { ui.strong("Choose the Original that the map list describes."); }
                    for (n,input) in self.request.inputs.iter().enumerate(){
                        if input.format==Format::Parent{
                            if self.registered.is_none(){ui.label(format!("Selected parent version · {} bytes for alignment",input.bytes.len()));}
                        }else{
                            let label=if self.registered.is_some() {format!("{} · {} bytes",self.paths[n].display(),input.bytes.len())}
                            else{format!("{} · {:?} · {} bytes",self.paths[n].display(),input.format,input.bytes.len())};
                            if choose_target && input.format!=Format::Csv { ui.radio_value(&mut self.map_target,Some(n),label); }
                            else { ui.label(label); }
                        }
                    }
                    if let Some(local)=&self.local {
                        ui.weak(format!("{} · LTDef · read locally",local.path.display()));
                    }
                }
            });
            if review_required {
                ui.checkbox(&mut self.reviewed,"I reviewed the selections, omissions and warnings");
            }
            dialog::actions(ui,|ui|{
                cancel=dialog::secondary(ui,"Cancel",true).clicked();
                if let Some(out)=&self.proposal{
                    let issue = self.history_error(out);
                    let ready = issue.is_none() && (self.selected.is_some() || out.images.is_empty()) && (self.reviewed || !review_required);
                    let button = dialog::primary(ui, "Continue", ready);
                    proceed = button.clicked();
                    if let Some(reason) = issue {
                        button.on_disabled_hover_text(reason);
                    }
                }else if self.running.is_none() && self.probe.is_none() && self.building.is_none(){
                    let ready = !choose_target || self.map_target.is_some();
                    let scope = if self.local.is_some() {
                        "Scans the images only. The LTDef stays on this computer. Identification uses the Original’s fingerprint and may look up a VIN from the file or folder name."
                    } else if matches!(self.purpose, Purpose::New{..}) {
                        "Scans the listed files. Identification uses the Original’s fingerprint and may look up a VIN from the file or folder name."
                    } else {
                        "Scans the listed file for this version."
                    };
                    send = if self.registered.is_some() {
                        dialog::primary(ui,"Convert",ready).clicked()
                    }else{
                        dialog::primary(ui, "Scan", ready).on_hover_text(scope).clicked()
                    };
                }
            });
        });
        if cancel || modal.should_close() {
            return Err(String::new());
        }
        if start {
            self.automatic = true;
            send = true;
        }
        proceed |= finish;
        if send {
            self.select_original()?;
            let converter = self.registered.as_ref().map(|provider| Converter::get(provider, registry)).transpose()?;
            if converter.is_none() {
                self.request.retain_inputs = true;
                self.request.check()?;
            }
            let (req, stop) = (self.request.clone(), self.stop.clone());
            let names = self.paths.iter().map(|p| basename(p)).collect::<Vec<_>>();
            let services = services.clone();
            // The flag is set only when this import is dropped, with the job: its answer is then thrown away.
            self.running = Some(Background::spawn(ctx, "project-import", move || {
                if stop.load(Ordering::Acquire) {
                    return Err(String::new());
                }
                if let Some(converter) = converter {
                    converter.convert(&req, &names, &stop)
                } else {
                    services.ok_or_else(|| NEED_SERVICE.to_owned()).and_then(|s| s.import_project_file(&req, stop.clone())).and_then(|p| {
                        p.check(&req)?;
                        Ok(Converted { proposal: p, titles: vec![], chips: None })
                    })
                }
            }));
        }
        if proceed && self.request.inputs[0].format == Format::Ols {
            self.build_native(services.ok_or(NEED_NATIVE)?, ctx)?;
            return Ok(false);
        }
        Ok(proceed)
    }

    fn select_original(&mut self) -> Result<(), String> {
        if let Some(original) = self.map_target {
            self.paths.swap(0, original);
            self.request.inputs.swap(0, original);
        }
        // Proposal::check requires the service to return these same raw bytes.
        // A malformed LTDef or a mismatched BIN stops before any network request.
        let first = &self.request.inputs[0];
        if self.registered.is_none()
            && first.format == Format::Bin
            && let Some(local) = &self.local
        {
            self.local_notes = local.review(&self.request.element, &first.bytes)?;
        }
        Ok(())
    }

    pub fn accept(mut self, app: &mut crate::EditorWindow) -> Result<(), String> {
        if !self.available(app.plugins.services(), app.online()) || !self.current(app.project.as_ref()) {
            return Err(NEED_SERVICE.into());
        }
        let mut result = self.proposal.take().ok_or("No result.")?;
        let n = self.selected.ok_or("Choose the image to use.")?;
        let mut image = result.images[n].clone();
        let name = self.titles.get(n).cloned().unwrap_or_else(|| image_name(&self.paths, &image, n));
        let path = self.paths[image.index].clone();
        let mut notes = std::mem::take(&mut result.notes);
        notes.push(format!("Verified image SHA-256 {}", image.sha256));
        if self.request.inputs[0].format == Format::Ols && self.delivered.is_none() {
            return Err(NEED_NATIVE.into());
        }
        let provider = self.registered.as_ref().map_or_else(|| hosted_import::converter("firmware.import v1"), |p| p.file.record());
        let conversion =
            self.delivered.as_ref().map_or_else(|| Conversion { provider, element: name, notes }, |project| project.conversion().clone());
        let original = self.request.inputs[image.index].bytes.clone();
        match &mut self.purpose {
            Purpose::Version { .. } => {
                let p = app.project.as_ref().ok_or("No project.")?;
                if let Some(delivered) = self.delivered.take() {
                    image.bytes = delivered.original()?;
                    if fsio::sha256_hex(&image.bytes) != image.sha256 {
                        return Err("The returned Original has changed.".into());
                    }
                }
                let mut wizard = crate::project::drop_in::ImportWizard::open_converted(p, &path, image, conversion, original)?;
                wizard.source_dates = result.version_dates.get(n).map(|d| (d.created, d.changed));
                if let Some(entry) = result.history.get(n) {
                    wizard.name.clone_from(&entry.name);
                    if !entry.comment.trim().is_empty() {
                        wizard.description = format!("{}\n\n{}", entry.comment, wizard.description);
                    }
                }
                wizard.registered = self.registered.take();
                app.tools.import_wizard = Some(wizard);
            }
            Purpose::New { root, destination, chips } => {
                let mut children = Vec::new();
                let mut kept = std::collections::HashSet::from([image.index]);
                for (j, other) in result.images.into_iter().enumerate() {
                    if j != n && self.include[j] && self.delivered.is_none() {
                        let source =
                            (self.registered.is_some() && kept.insert(other.index)).then(|| self.request.inputs[other.index].bytes.clone());
                        let name = self.titles.get(j).map_or_else(
                            || image_name(&self.paths, &other, j),
                            |title| format!("{} · {title}", basename(&self.paths[other.index])),
                        );
                        children.push(Child { name, path: self.paths[other.index].clone(), image: other, source });
                    }
                }
                let hosted = self.registered.is_none() && self.delivered.is_none();
                let mut dialog = crate::project::new::NewProjectDialog::from_file(
                    path,
                    image.bytes,
                    root.clone(),
                    app.services().filter(|_| hosted),
                    hosted,
                    &app.ctx,
                );
                dialog.layout = image.layout;
                dialog.chips = chips.take();
                dialog.conversion = Some(conversion);
                dialog.destination = destination.take();
                dialog.reviewed_properties(result.metadata, self.delivered.is_some());
                let retained = |format| {
                    self.request
                        .inputs
                        .iter()
                        .zip(&self.paths)
                        .find(|(input, _)| input.format == format)
                        .map(|(input, path)| (path.clone(), input.bytes.clone()))
                };
                dialog.rebuild = Some(Rebuild {
                    registered: self.registered.take(),
                    native: self.delivered.take(),
                    high_chip: retained(Format::High),
                    map_list: retained(Format::Csv),
                    local: self.local.take().filter(|_| self.maps && n == 0),
                    children,
                    original,
                    definition: result.definition.filter(|_| self.maps && n == 0),
                });
                app.tools.new_project = Some(dialog);
            }
        }
        Ok(())
    }
}

fn image_name(paths: &[PathBuf], img: &Image, n: usize) -> String {
    if let Some(off) = img.offset {
        format!("Slot {} at 0x{off:X}", n + 1)
    } else {
        paths[img.index].file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}

use le_services::project_import::native::{map_target, read_maps};

struct Child {
    name: String,
    path: PathBuf,
    image: Image,
    source: Option<Arc<Vec<u8>>>,
}

pub struct Rebuild {
    pub(crate) registered: Option<Registered>,
    native: Option<native::Delivered>,
    // Retain exactly what was reviewed, even if the chosen paths now hold other bytes.
    high_chip: Option<(PathBuf, Arc<Vec<u8>>)>,
    map_list: Option<(PathBuf, Arc<Vec<u8>>)>,
    local: Option<LocalDefinition>,
    pub original: Arc<Vec<u8>>,
    children: Vec<Child>,
    pub definition: Option<Vec<u8>>,
}

impl Rebuild {
    pub fn has_native(&self) -> bool {
        self.native.is_some()
    }
    pub fn install(&self, folder: &Path, name: &str, properties: &std::collections::BTreeMap<String, String>) -> Result<Project, String> {
        self.native.as_ref().ok_or(NEED_NATIVE)?.install(folder, name, properties)
    }
    pub fn apply(&self, p: &mut Project, source: &Path, conversion: Conversion) -> Result<(), String> {
        let base = p.versions().original_version_id.clone();
        let original = p.version_bytes(&base, 0).map_err(|e| e.to_string())?;
        if let Some(local) = &self.local {
            local.apply(p, &original)?;
        } else if let Some(bytes) = &self.definition {
            let (maps, _) = read_maps(bytes, &p.active_element().element_id, &original)?;
            let mut pack = maps.pack;
            let definition_path = self.map_list.as_ref().map_or(source, |(path, _)| path.as_path());
            let provider =
                self.registered.as_ref().and_then(|r| r.maps.as_ref()).map_or_else(|| conversion.provider.clone(), |p| p.record());
            hosted_import::stamp_source(&mut pack, definition_path, provider);
            let id = pack.pack_id.clone();
            p.save_pack(pack).map_err(|e| e.to_string())?;
            if let Some((path, input)) = &self.map_list {
                p.keep_map_list_bytes(path, &id, input).map_err(|e| e.to_string())?;
            }
        }
        for Child { name, path, image: img, source } in &self.children {
            let props = VersionProps {
                name: name.clone(),
                notes: format!("Reconstructed from {}. Verified SHA-256 {}", path.display(), img.sha256),
                state: String::new(),
            };
            let id = p.import_with_layout(&base, 0, img.bytes.clone(), props, Some(path), img.layout.clone()).map_err(|e| e.to_string())?;
            if let Some(input) = source {
                let receipt = Conversion {
                    provider: conversion.provider.clone(),
                    element: name.clone(),
                    notes: vec![format!("Verified image SHA-256 {}", img.sha256)],
                };
                p.keep_converted_bytes(&id, path, receipt, input).map_err(|e| e.to_string())?;
            }
            let restored = p.version_bytes(&id, 0).map_err(|e| e.to_string())?;
            if fsio::sha256_hex(&restored) != img.sha256 {
                return Err("A rebuilt version failed its SHA-256 check.".into());
            }
        }
        if let Some((path, input)) = &self.high_chip {
            p.keep_converted_bytes(&base, path, conversion.clone(), input).map_err(|e| e.to_string())?;
        }
        p.keep_converted_bytes(&base, source, conversion, &self.original).map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
