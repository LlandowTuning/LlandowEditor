//! Map list intake. Native LTDef, registered map converters and account jobs share a verified preview.
mod ols;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use eframe::egui;
use le_core::ltdef::{self, Imported};
use le_core::maps::{self, AxisSource, Origin, Pack};
use le_core::project::{Project, fsio};
use le_services::conversion::Converted;
use le_services::{ConvertTarget, MapConverter, ProviderInfo, ServiceKind, ServiceRegistry};
use le_services::{LtDefAddress, LtDefFormat as Format, LtDefRequest, Services};
use le_ui::dialog;

use crate::app::background::Background;

const PAIR_MAX: u64 = 67_092_480;
pub const NEED_SERVICE: &str =
    "No ready map converter recognises this file. Choose an LTDef definition file or enable a compatible plugin.";

pub fn pick(registry: &ServiceRegistry) -> Option<PathBuf> {
    let mut extensions = registry.ready_converter_extensions(ServiceKind::MapConvert);
    extensions.extend(["ltdef", "csv", "a2l", "kp", "xdf", "xml", "btp", "ols"].map(str::to_owned));
    extensions.sort();
    extensions.dedup();
    rfd::FileDialog::new()
        .set_title("Import map list")
        .add_filter("Definitions and patches", &extensions)
        .add_filter("LlandowEditor definition", &[ltdef::EXTENSION])
        .add_filter("All files", &["*"])
        .pick_file()
}

pub(crate) fn is_native(path: &Path, bytes: &[u8]) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ltdef::EXTENSION)) || ltdef::looks_like(bytes)
}

/// Ownership belongs to the selected file and original memory. Switching
/// converters never grants access to packs owned by a detector or the user.
pub(super) fn file_owner(path_key: &str, element: &str, digest: &str) -> String {
    let key = format!("{path_key}\0{element}\0{digest}");
    format!("@file:{}", fsio::sha256_hex(key.as_bytes()))
}

/// The answer of a conversion service or plugin. Its protocol allows older
/// versions of the format than a file may have.
fn read_answer(bytes: &[u8], element: &ltdef::ElementInfo, original: &[u8]) -> Result<ltdef::Read, String> {
    checked(ltdef::read_converted(bytes, std::slice::from_ref(element), Some(original))?, element)
}

fn checked(mut r: ltdef::Read, element: &ltdef::ElementInfo) -> Result<ltdef::Read, String> {
    if matches!(r.placement.fit, ltdef::Fit::Different(_))
        || (!r.target.sha256.is_empty() && !r.target.sha256.eq_ignore_ascii_case(&element.sha256))
        || r.target.length != element.length
        || r.placement.element_id != element.element_id
    {
        return Err("The definition does not match the selected original.".into());
    }
    let got = &mut r.imported;
    if let Some(report) = &got.pack.source {
        got.skipped.extend(report.skipped.iter().map(|s| (s.name.clone(), s.reason.clone())));
        got.losses.extend(report.losses.iter().map(|l| (l.what.clone(), l.count)));
    }
    Ok(r)
}

pub(crate) fn read_local(bytes: &[u8], file_name: &str, element: &ltdef::ElementInfo, original: &[u8]) -> Result<ltdef::Read, String> {
    let mut r = checked(ltdef::read(bytes, std::slice::from_ref(element), Some(original))?, element)?;
    let got = &mut r.imported;
    // The native reader discards any provider identity embedded in the document.
    ltdef::record_source(&mut got.pack, "LTDef", file_name, &got.skipped, &got.losses);
    Ok(r)
}

fn format(path: &Path) -> Result<Format, String> {
    match path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase().as_str() {
        "ltdef" => Ok(Format::Native),
        "btp" => Ok(Format::BinToolz),
        "csv" => Ok(Format::WinolsCsv),
        "xml" => Ok(Format::RomRaider),
        "a2l" => Ok(Format::A2l),
        "kp" => Ok(Format::WinolsKp),
        "xdf" => Ok(Format::Xdf),
        _ => Err("Choose LTDef, WinOLS CSV, A2L, KP, XDF, RomRaider XML or a BinToolz patch.".into()),
    }
}

/// The account route determines provenance. Never use provider details embedded
/// in the selected file or in the returned pack.
pub(super) fn converter(version: &str) -> le_core::provenance::ProviderRecord {
    le_core::provenance::ProviderRecord {
        id: "account-service".into(),
        name: "Llandow Tuning".into(),
        version: version.into(),
        source: le_core::provenance::EXTENSION.into(),
        plugin_hash: None,
        contract: 1,
    }
}

/// A returned LTDef is the transport, not necessarily the selected file format.
/// Preserve converter-specific revisions such as KP 839 and the full loss report.
pub(super) fn stamp_source<'p>(pack: &'p mut Pack, path: &Path, provider: le_core::provenance::ProviderRecord) -> &'p str {
    let source = pack.source.get_or_insert_with(Default::default);
    source.file_name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let kind = format(path);
    if source.format.trim().is_empty() || matches!(kind, Ok(Format::Native)) {
        let custom;
        source.format = match kind {
            Ok(Format::A2l) => "A2L",
            Ok(Format::WinolsKp) => "WinOLS KP",
            Ok(Format::WinolsCsv) => "WinOLS CSV",
            Ok(Format::Xdf) => "XDF",
            Ok(Format::RomRaider) => "RomRaider XML",
            Ok(Format::Native) => "LTDef",
            Ok(Format::BinToolz) => "BinToolz BTP",
            Err(_) if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ols")) => "WinOLS OLS",
            Err(_) => {
                custom = path.extension().unwrap_or_default().to_string_lossy().to_ascii_uppercase();
                &custom
            }
        }
        .into();
    }
    source.converter = Some(provider);
    &source.format
}

#[derive(Debug, PartialEq)]
enum Placement {
    Automatic,
    Base(u64),
    Segments(Vec<(u64, u64, u64)>),
}

fn address(text: &str, len: u64) -> Result<Placement, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Placement::Automatic);
    }
    let hex = |x: &str| {
        let x = x.trim();
        let digits = x.strip_prefix("0x").or_else(|| x.strip_prefix("0X")).unwrap_or(x);
        u64::from_str_radix(digits, 16).map_err(|_| format!("Invalid hex value ‘{x}’."))
    };
    if !text.contains(':') {
        let base = hex(text)?;
        base.checked_add(len.saturating_sub(1)).ok_or("The base address overflows.")?;
        return Ok(Placement::Base(base));
    }
    let mut segments = Vec::new();
    for line in text.lines().map(str::trim).filter(|x| !x.is_empty()) {
        let parts: Vec<_> = line.split(':').collect();
        let [a, b, c] = parts.as_slice() else { return Err("Enter CPU start, file offset and length separated by colons.".into()) };
        let (cpu, file, size) = (hex(a)?, hex(b)?, hex(c)?);
        if segments.len() >= 64 || size == 0 || cpu.checked_add(size - 1).is_none() || file.checked_add(size).is_none_or(|end| end > len) {
            return Err("Use up to 64 non-empty segments that fit the image and CPU address space.".into());
        }
        let overlaps = |x: u64, y: u64, n: u64| if x <= y { y - x < size } else { x - y < n };
        if segments.iter().any(|&(a, b, n)| overlaps(cpu, a, n) || overlaps(file, b, n)) {
            return Err("CPU or file ranges overlap.".into());
        }
        segments.push((cpu, file, size));
    }
    Ok(Placement::Segments(segments))
}

#[derive(Clone, PartialEq, Eq)]
enum Route {
    Direct,
    Account,
    Registered(ProviderInfo),
}

fn available<'a>(registry: &'a ServiceRegistry, provider: &ProviderInfo) -> Option<&'a Arc<dyn MapConverter>> {
    registry
        .map_converters()
        .iter()
        .find_map(|(info, service)| (info == provider && registry.state_of(&info.id).is_ready()).then_some(service))
}

#[derive(Clone)]
pub struct Source {
    route: Route,
    pub path: PathBuf,
    pub bytes: Arc<Vec<u8>>,
    pub element: usize,
    path_key: String,
    project: String,
    root: PathBuf,
    original: String,
    id: String,
    digest: String,
    generation: u64,
}
impl Source {
    pub fn new(project: &Project, path: &Path, element: usize) -> Result<Self, String> {
        // Capture the selected file's identity at the same time as its contents.
        // A path can be changed or removed while the hosted job is running.
        let canonical = path.canonicalize().map_err(|e| e.to_string())?;
        let max =
            if crate::project::drop_in::is_ols(path) { le_core::limits::MAX_OLS_BYTES } else { le_core::limits::MAX_DEFINITION_BYTES };
        let bytes = fsio::read_bounded(&canonical, max).map_err(|e| e.to_string())?;
        if bytes.is_empty() {
            return Err("Empty definition file.".into());
        }
        let mut source = Self {
            route: if is_native(path, &bytes) { Route::Direct } else { Route::Account },
            path: path.into(),
            path_key: fsio::sha256_hex(canonical.as_os_str().as_encoded_bytes()),
            bytes: Arc::new(bytes),
            element,
            project: project.manifest().project_id.clone(),
            root: project.root().into(),
            original: project.versions().original_version_id.clone(),
            id: String::new(),
            digest: String::new(),
            generation: project.pack_generation(),
        };
        source.select(project, element)?;
        Ok(source)
    }
    /// A definition this program made in memory from another project of the
    /// library (`crate::project::similar`). It is read as a definition file
    /// is, never sent anywhere, and `key` stands in for the path: the same
    /// project offered again refreshes the pack it gave before.
    pub(crate) fn held(project: &Project, file_name: &str, key: &str, bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() as u64 > le_core::limits::MAX_DEFINITION_BYTES || !ltdef::looks_like(&bytes) {
            return Err("The maps of that project could not be handed over.".into());
        }
        let mut source = Self {
            route: Route::Direct,
            path: file_name.into(),
            path_key: fsio::sha256_hex(key.as_bytes()),
            bytes: Arc::new(bytes),
            element: 0,
            project: project.manifest().project_id.clone(),
            root: project.root().into(),
            original: project.versions().original_version_id.clone(),
            id: String::new(),
            digest: String::new(),
            generation: project.pack_generation(),
        };
        source.select(project, project.active_index())?;
        Ok(source)
    }
    fn select(&mut self, p: &Project, i: usize) -> Result<(), String> {
        let e = p.manifest().elements.get(i).ok_or("No matching memory element.")?;
        self.digest = fsio::sha256_hex(p.original(i).ok_or("Missing original.")?);
        self.element = i;
        self.id = e.element_id.clone();
        Ok(())
    }
    pub fn current(&self, p: &Project) -> bool {
        p.is_writable()
            && self.root == p.root()
            && self.project == p.manifest().project_id
            && self.original == p.versions().original_version_id
            && self.generation == p.pack_generation()
            && p.manifest().elements.get(self.element).is_some_and(|e| e.element_id == self.id)
    }
    pub fn matches(&self, p: &Project) -> bool {
        self.current(p) && p.original(self.element).is_some_and(|b| fsio::sha256_hex(b) == self.digest)
    }
    /// Project-only key. Keep revisions at the same path together, but separate
    /// identical filenames in different directories and distinct original memories.
    /// '@' cannot occur in a detector ID. No local path is stored in a pack.
    pub fn owner(&self) -> String {
        file_owner(&self.path_key, &self.id, &self.digest)
    }
    pub fn account(&self) -> bool {
        self.route == Route::Account
    }
    pub fn available(&self, online: bool, registry: &ServiceRegistry) -> bool {
        match &self.route {
            Route::Direct => true,
            Route::Account => online,
            Route::Registered(provider) => available(registry, provider).is_some(),
        }
    }
    pub(crate) fn stamp<'p>(&self, pack: &'p mut Pack, legacy: bool) -> &'p str {
        let provider = match &self.route {
            Route::Registered(info) => info.record(),
            Route::Account => converter(if legacy { "definitions.convert v1" } else { "definitions.ltdef v1" }),
            Route::Direct => unreachable!("a native file is never converted"),
        };
        stamp_source(pack, &self.path, provider)
    }
    pub(crate) fn definition(&self, p: &Project, output: &Output) -> Result<(ltdef::Read, String), String> {
        let original = p.original(self.element).ok_or("Missing original.")?;
        let element = ltdef::ElementInfo {
            element_id: self.id.clone(),
            name: p.manifest().elements[self.element].name.clone(),
            length: original.len() as u64,
            sha256: self.digest.clone(),
        };
        let file = self.file();
        if self.route == Route::Direct {
            return Ok((read_local(&self.bytes, &file, &element, original)?, "LTDef".into()));
        }
        let mut r = match output {
            Output::Native(bytes) if !self.is_ols() => read_answer(bytes, &element, original)?,
            Output::Project { bytes, notes, .. } if self.is_ols() => {
                let mut read = read_answer(bytes, &element, original)?;
                if read.placement.fit != ltdef::Fit::Same {
                    return Err("The recovered maps do not match the selected Original.".into());
                }
                read.notes.extend(notes.iter().cloned());
                read
            }
            _ => return Err("Missing or unexpected conversion result.".into()),
        };
        let got = &mut r.imported;
        let format = if let Output::Project { provider, .. } = output {
            stamp_source(&mut got.pack, &self.path, provider.clone()).to_owned()
        } else {
            self.stamp(&mut got.pack, false).to_owned()
        };
        ltdef::record_source(&mut got.pack, &format, &file, &got.skipped, &got.losses);
        let label = match &self.route {
            Route::Registered(info) => info.record().label(),
            _ => "Llandow Tuning".into(),
        };
        Ok((r, format!("{format} · {label}")))
    }
    pub fn file(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
    pub fn stem(&self) -> String {
        self.path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
    }
}

pub enum Output {
    Local,
    Native(Vec<u8>),
    Project { bytes: Vec<u8>, provider: le_core::provenance::ProviderRecord, notes: Vec<String> },
    Legacy(String, Imported),
}
pub struct Reply {
    pub source: Source,
    pub output: Output,
}
struct Pending {
    source: Source,
    rx: Background<Result<Output, String>>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

type Probe = Background<(Vec<ProviderInfo>, Vec<String>)>;
type Convert = Box<dyn FnOnce(&Arc<AtomicBool>) -> Result<Output, String> + Send>;

#[derive(Default)]
pub struct Import {
    chosen: Option<Source>,
    probe: Option<Probe>,
    routes: Vec<Route>,
    placement: String,
    legacy: bool,
    pending: Option<Pending>,
}
impl Import {
    pub fn busy(&self) -> bool {
        self.chosen.is_some() || self.pending.is_some()
    }

    pub fn cancel_hosted(&mut self) {
        if self.pending.as_ref().is_some_and(|p| p.source.account())
            || (self.probe.is_none() && self.chosen.as_ref().is_some_and(Source::account))
        {
            *self = Self::default();
        }
    }

    pub fn choose(&mut self, p: &Project, path: &Path, online: bool, registry: &ServiceRegistry) -> Result<Option<Reply>, String> {
        if self.busy() {
            return Err("Finish the current import first.".into());
        }
        if !p.is_writable() {
            return Err("Open a writable project first.".into());
        }
        self.choose_source(Source::new(p, path, p.active_index())?, p, online, registry)
    }

    /// As [`Import::choose`], for a source that is already read.
    pub(crate) fn choose_source(
        &mut self,
        source: Source,
        p: &Project,
        online: bool,
        registry: &ServiceRegistry,
    ) -> Result<Option<Reply>, String> {
        if self.busy() {
            return Err("Finish the current import first.".into());
        }
        if !p.is_writable() {
            return Err("Open a writable project first.".into());
        }
        let path = source.path.as_path();
        let mut next = Self::default();
        if source.route == Route::Direct {
            // Native definitions never go to a converter, even for recognition.
            if p.manifest().elements.len() == 1 {
                return Ok(Some(Reply { source, output: Output::Local }));
            }
            next.routes.push(Route::Direct);
        } else if source.is_ols() {
            if !online {
                return Err(ols::NEED_PROVIDER.into());
            }
            // Only the native project service may receive a WinOLS file.
            next.routes.push(Route::Account);
        } else {
            if online && matches!(format(path), Ok(f) if f != Format::Native) {
                next.routes.push(Route::Account);
            }
            if !registry.map_converters().is_empty() {
                let registry = registry.clone();
                let name = source.file();
                let bytes = source.bytes.clone();
                // Polled every frame while it runs, so it needs no window to wake.
                next.probe = Some(Background::start(None, "map-import-probe", move || {
                    let options = registry.ready_map_converters_for(&name, &bytes[..bytes.len().min(4096)]);
                    (options.ready.into_iter().map(|(info, _)| info).collect(), options.skipped.iter().map(|s| s.message()).collect())
                }));
            } else if next.routes.is_empty() {
                return Err(NEED_SERVICE.into());
            }
        }
        next.chosen = Some(source);
        *self = next;
        Ok(None)
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Project,
        services: Option<Services>,
        registry: &ServiceRegistry,
    ) -> Result<Option<Reply>, String> {
        if !self.busy() {
            return Ok(None);
        }
        let result = self.poll(ctx, p, services, registry);
        if !matches!(result, Ok(None)) {
            *self = Self::default();
        }
        result
    }

    fn poll(
        &mut self,
        ctx: &egui::Context,
        p: &Project,
        services: Option<Services>,
        registry: &ServiceRegistry,
    ) -> Result<Option<Reply>, String> {
        let online = services.is_some();
        if let Some(rx) = &self.probe {
            match rx.poll() {
                Some(Ok((providers, skipped))) => {
                    self.probe = None;
                    self.routes.retain(|r| r != &Route::Account || online);
                    self.routes.extend(providers.into_iter().filter(|info| available(registry, info).is_some()).map(Route::Registered));
                    let Some(first) = self.routes.first() else {
                        return Err(if skipped.is_empty() { NEED_SERVICE.into() } else { skipped.join(" ") });
                    };
                    self.chosen.as_mut().unwrap().route = first.clone();
                }
                None => ctx.request_repaint_after(std::time::Duration::from_millis(45)),
                Some(Err(failed)) => return Err(failed.message("Checking map converters failed.")),
            }
        }
        let source = self.pending.as_ref().map(|job| &job.source).or(self.chosen.as_ref()).unwrap();
        if !source.current(p) {
            return Err("Project or original changed. Choose the definition again.".into());
        }
        if self.probe.is_none() && !source.available(online, registry) {
            return Err("The selected converter is no longer available.".into());
        }
        let (mut send, mut cancel, mut open) = (false, false, true);
        let mut selected = source.element;
        let mut route = source.route.clone();
        let title = if route == Route::Direct { "Select memory for LTDef" } else { "Import map definitions" };
        dialog::window(ctx, title).open(&mut open).default_width(540.).collapsible(false).show(ctx, |ui| {
            ui.strong(format!("{} · {} bytes", source.file(), source.bytes.len()));
            if self.probe.is_some() {
                ui.spinner();
                ui.label("Checking map converters…");
            } else if self.chosen.is_some() {
                if self.routes.len() > 1 {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Converter");
                        for option in &self.routes {
                            let label = match option {
                                Route::Account if online => "Llandow Tuning".to_owned(),
                                Route::Registered(info) if available(registry, info).is_some() => info.record().label(),
                                _ => continue,
                            };
                            ui.radio_value(&mut route, option.clone(), label);
                        }
                    });
                } else if let Route::Registered(info) = &route {
                    ui.label(info.record().label());
                }
                let choices = &p.manifest().elements;
                let memory = |index: usize| {
                    let e = &choices[index];
                    format!("{} · {} bytes", if e.name.trim().is_empty() { &e.element_id } else { &e.name }, e.length)
                };
                egui::ComboBox::from_label("Original memory element").selected_text(memory(source.element)).show_ui(ui, |ui| {
                    for (i, e) in choices.iter().enumerate() {
                        ui.selectable_value(&mut selected, i, memory(i)).on_hover_text(&e.element_id);
                    }
                });
                let size = p.original(selected).map_or(0, |b| b.len()) as u64;
                match &route {
                    Route::Direct => send = ui.button("Review maps").clicked(),
                    Route::Registered(_) => {
                        send = ui.button("Convert").on_hover_text("Use the selected definition file and original memory").clicked()
                    }
                    Route::Account if source.is_ols() => {
                        ui.label("Import saved maps only. Project maps and versions stay unchanged.");
                        let ready = services.as_ref().is_some_and(|s| s.supports_native_project(le_services::project_import::Format::Ols));
                        if !ready {
                            ui.label(ols::NEED_PROVIDER);
                        }
                        send = ui.add_enabled(ready && size > 0, egui::Button::new("Convert")).clicked();
                    }
                    Route::Account => {
                        let f = format(&source.path).expect("known account format");
                        if f == Format::WinolsKp {
                            ui.checkbox(&mut self.legacy, "Use the older KP-only converter");
                        }
                        if f == Format::WinolsCsv {
                            ui.label("This converter accepts WinOLS semicolon map exports. Open measurement logs in Analyser.");
                        }
                        if f == Format::RomRaider {
                            ui.label("Choose a RomRaider ECU XML containing its base definitions.");
                        }
                        if f == Format::A2l {
                            let label = ui
                                .label("Hex base, or one CPU start : file offset : length per line. Leave empty for automatic placement.");
                            ui.add(
                                egui::TextEdit::multiline(&mut self.placement).desired_rows(3).hint_text("800000:0:1000\n900000:1000:2000"),
                            )
                            .labelled_by(label.id);
                        }
                        let placement = address(&self.placement, size);
                        match &placement {
                            Err(e) => {
                                ui.colored_label(ui.visuals().error_fg_color, e);
                            }
                            Ok(Placement::Segments(v)) => {
                                for (a, b, n) in v {
                                    ui.monospace(format!("CPU {a:X}–{:X} → file {b:X}–{:X}", a + (n - 1), b + (n - 1)));
                                }
                            }
                            _ => {}
                        }
                        ui.separator();
                        let fits = if f == Format::BinToolz && source.bytes.len() > 4 << 20 {
                            false
                        } else if self.legacy {
                            source.bytes.len() as u64 <= le_services::conversion::MAX_INPUT_BYTES
                        } else {
                            source.bytes.len() as u64 + size <= PAIR_MAX
                        };
                        if !fits {
                            ui.colored_label(ui.visuals().error_fg_color, "The selected input exceeds the service limit.");
                        }
                        let scope = if self.legacy {
                            "KP file and original memory ID, hash and length"
                        } else {
                            "Selected file and original ECU image"
                        };
                        send = ui
                            .add_enabled(placement.is_ok() && fits && size > 0, egui::Button::new("Convert"))
                            .on_hover_text(scope)
                            .clicked();
                    }
                }
            } else {
                ui.spinner();
                ui.label("Converting…");
            }
            cancel = ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
        if cancel || !open {
            *self = Self::default();
            return Ok(None);
        }
        if let Some(source) = &mut self.chosen {
            source.route = route;
            if selected != source.element {
                source.select(p, selected)?;
            }
        }
        if send {
            let source = self.chosen.take().ok_or("Choose a definition first.")?;
            if !source.matches(p) {
                return Err("Import target changed.".into());
            }
            if source.route == Route::Direct {
                return Ok(Some(Reply { source, output: Output::Local }));
            }
            let binary = || p.original(source.element).map(<[u8]>::to_vec).ok_or("Missing original.");
            let convert: Convert = match &source.route {
                Route::Account if source.is_ols() => {
                    let service = services.ok_or(ols::NEED_PROVIDER)?;
                    let file = source.clone();
                    Box::new(move |stop| ols::convert(&file, service, stop))
                }
                Route::Registered(info) => {
                    let binary = binary()?;
                    let service = available(registry, info).ok_or("The converter is unavailable.")?.clone();
                    let file = source.clone();
                    Box::new(move |_| {
                        let target = ConvertTarget { image: &binary, sha256: &file.digest };
                        service.convert(&file.file(), &file.bytes, &target).map(|text| Output::Native(text.into_bytes()))
                    })
                }
                Route::Account => {
                    let binary = binary()?;
                    let services = services.ok_or(NEED_SERVICE)?;
                    let f = format(&source.path)?;
                    let placement = address(&self.placement, binary.len() as u64)?;
                    let legacy = self.legacy && f == Format::WinolsKp;
                    let file = source.clone();
                    Box::new(move |stop| {
                        let address = match placement {
                            Placement::Automatic => LtDefAddress::Automatic,
                            Placement::Base(base) => LtDefAddress::Base(base),
                            Placement::Segments(ref v) => LtDefAddress::Segments(v),
                        };
                        let context = le_services::online::UploadContext::unknown();
                        let request = LtDefRequest {
                            element: &file.id,
                            format: f,
                            definition: &file.bytes,
                            binary: &binary,
                            address,
                            retain_inputs: true,
                            context: &context,
                        };
                        if legacy {
                            let reply = services.import_legacy_kp(&request, stop)?;
                            let (label, got) = prepare(reply, &file.id, binary.len() as u64)?;
                            Ok(Output::Legacy(label, got))
                        } else {
                            services.import_definition(&request, stop).map(Output::Native)
                        }
                    })
                }
                Route::Direct => unreachable!(),
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let stop = cancel.clone();
            // The flag is set only when the job is dropped: its answer is then thrown away.
            let rx = Background::spawn(ctx, "lt-definition", move || {
                if stop.load(Ordering::Acquire) {
                    return Err(String::new());
                }
                convert(&stop)
            });
            self.pending = Some(Pending { source, rx, cancel });
        }
        let Some(job) = &self.pending else { return Ok(None) };
        let Some(result) = job.rx.answer("Definition worker stopped.") else { return Ok(None) };
        let job = self.pending.take().unwrap();
        if !job.source.matches(p) {
            return Err("The original changed. Conversion discarded.".into());
        }
        Ok(Some(Reply { source: job.source.clone(), output: result? }))
    }
}

fn prepare(reply: Converted, element: &str, length: u64) -> Result<(String, Imported), String> {
    if !reply.pack["maps"].is_array() {
        return Err("the converted pack is missing its map list".into());
    }
    let mut pack: Pack = serde_json::from_value(reply.pack).map_err(|e| format!("invalid converted pack: {e}"))?;
    pack.check_schema()?;
    if pack.origin != Origin::Imported {
        return Err("the service returned an unsupported pack origin".into());
    }
    pack.validate()?;
    let length = usize::try_from(length).map_err(|_| "the project image is too large for this editor")?;
    // Keep the complete definition (including metadata and address mapping).
    // Only the editor can assign local IDs, ownership and converter provenance.
    pack.pack_id = maps::new_id();
    pack.owner = None;
    pack.dismissed.clear();
    if let Some(info) = &mut pack.source {
        info.converter = None;
    }
    for map in &mut pack.maps {
        if map.element_id != element {
            return Err(format!("{} belongs to a different element", map.name));
        }
        map.validate(length).map_err(|e| format!("{}: {e}", map.name))?;
        for (axis, count) in [(&map.x_axis, map.columns), (&map.y_axis, map.rows)] {
            if let AxisSource::Fixed { values } = &axis.source
                && values.len() != count as usize
            {
                return Err(format!("{} has an incomplete fixed axis", map.name));
            }
        }
        map.map_id = maps::new_id();
    }
    for s in &pack.symbols {
        if s.kind == le_core::symbols::SymbolKind::File {
            if s.element_id != element {
                return Err(format!("symbol {} belongs to a different element", s.name));
            }
            s.validate_in(length).map_err(|e| format!("symbol {}: {e}", s.name))?;
        }
    }
    for t in &pack.fault_tables {
        if t.element_id != element {
            return Err(format!("fault table {} belongs to a different element", t.name));
        }
        t.validate_in(length).map_err(|e| format!("fault table {}: {e}", t.name))?;
    }
    // Definition patches (XDFPATCH), checked the same way.
    for patch in &mut pack.patches {
        if patch.element_id != element {
            return Err(format!("patch {} belongs to a different element", patch.name));
        }
        patch.validate(length)?;
        patch.patch_id = maps::new_id();
    }
    // The import window shows this line as the format.
    let mut format = format!("{} · Llandow Tuning", reply.format);
    if !reply.symbols.is_empty() {
        format.push_str(&format!(
            "\n{} symbols (measurements) came with it; the editor keeps symbols, but the service's list has no agreed form yet, so they were not added.",
            reply.symbols.len()
        ));
    }
    let skipped: Vec<(String, String)> = reply.skipped.into_iter().map(|s| (s.name, s.reason)).collect();
    let losses: Vec<(String, usize)> = reply.losses.into_iter().map(|l| (l.what, l.count)).collect();
    // The report stays with the pack (the file's name is added when the import is previewed).
    le_core::ltdef::record_source(&mut pack, &reply.format, "", &skipped, &losses);
    pack.schema_version = maps::PACK_SCHEMA_VERSION;
    Ok((format, Imported { pack, skipped, losses, differing: Vec::new() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::DataMode;
    use le_core::maps::MapDef;

    fn receipt(address: u64) -> Converted {
        let mut source = Pack::new("Torque", Origin::Imported);
        let mut map = MapDef::new("Load", "flash", address, 2, 1, DataMode::U16HiLo);
        map.symbol = "KFMIRL".into();
        source.maps.push(map);
        serde_json::from_value(serde_json::json!({ "format":"WinOLS KP 839", "pack":source,
            "skipped":[{"name":"Bits","reason":"bit fields"}], "losses":[{"what":"radix","count":1}] }))
        .unwrap()
    }

    #[test]
    fn file_extension_identifies_the_input_format_when_the_gateway_only_supplies_ltdef() {
        for (file, expected) in [
            ("fuel.CsV", "WinOLS CSV"),
            ("turbo.kp", "WinOLS KP"),
            ("adjust.XDF", "XDF"),
            ("power.xml", "RomRaider XML"),
            ("ecu.a2l", "A2L"),
            ("boost.ltdef", "LTDef"),
            ("patch.btp", "BinToolz BTP"),
            ("project.ols", "WinOLS OLS"),
        ] {
            let mut pack = Pack::new("Definitions", Origin::Imported);
            let path = Path::new("local-folder").join(file);
            let provider = converter(if file.ends_with(".ols") { "firmware.import v1" } else { "definitions.ltdef v1" });
            assert_eq!(stamp_source(&mut pack, &path, provider.clone()), expected);
            let source = pack.source.unwrap();
            assert_eq!(source.file_name, file);
            assert_eq!(source.converter, Some(provider));
        }
    }

    #[test]
    fn a_definition_of_any_minor_version_is_read_from_a_file_and_from_a_converter() {
        let bytes = vec![7u8; 16];
        let element = ltdef::ElementInfo { element_id: "flash".into(), name: "Flash".into(), length: 16, sha256: fsio::sha256_hex(&bytes) };
        let answer = |minor: u32| {
            serde_json::to_vec(&serde_json::json!({
                "format": "ltdef", "formatVersion": { "major": 1, "minor": minor }, "definition": { "name": "Fuel" },
                "target": { "length": 16, "sha256": element.sha256 },
                "maps": [{ "mapId": "m1", "name": "Fuel", "address": 0, "columns": 2, "rows": 2, "storage": "u8", "factor": 1 }]
            }))
            .unwrap()
        };
        for minor in 0..=ltdef::FORMAT_MINOR {
            assert_eq!(read_local(&answer(minor), "fuel.ltdef", &element, &bytes).unwrap().imported.pack.maps.len(), 1);
            assert_eq!(read_answer(&answer(minor), &element, &bytes).unwrap().imported.pack.maps.len(), 1);
        }
    }

    #[test]
    fn hosted_reversed_rows_require_the_pack_version_that_preserves_them() {
        let converted = |version: u32| {
            let mut reply = receipt(100);
            reply.pack["schemaVersion"] = serde_json::json!(version);
            reply.pack["maps"][0]["rows"] = serde_json::json!(3);
            reply.pack["maps"][0]["rowsReversed"] = serde_json::json!(true);
            prepare(reply, "flash", 512)
        };
        assert!(converted(1).err().unwrap().contains("rowsReversed"));
        assert!(converted(maps::PACK_SCHEMA_VERSION + 1).is_err());
        let mut later = receipt(100);
        later.pack["schemaVersion"] = serde_json::json!(3);
        later.pack["maps"][0]["xAxis"]["encoding"] = serde_json::json!("add");
        assert!(prepare(later, "flash", 512).err().unwrap().contains("cumulativeAxes"));
        let (_, imported) = converted(2).unwrap();
        assert_eq!(imported.pack.schema_version, maps::PACK_SCHEMA_VERSION);
        assert_eq!(imported.pack.maps[0].cell_offset(0, 1), 110);
    }

    #[test]
    fn imported_result_gets_local_ids_and_retains_symbol_and_losses() {
        let reply = receipt(508);
        let copy = reply.pack.clone();
        let old_pack = reply.pack["packId"].as_str().unwrap().to_owned();
        let old_map = reply.pack["maps"][0]["mapId"].as_str().unwrap().to_owned();
        let (format, got) = prepare(reply, "flash", 512).unwrap();
        assert_eq!(format, "WinOLS KP 839 · Llandow Tuning");
        assert_ne!(got.pack.pack_id, old_pack);
        assert_ne!(got.pack.maps[0].map_id, old_map);
        assert_eq!(got.pack.maps[0].symbol, "KFMIRL");
        assert_eq!(got.skipped, [("Bits".to_string(), "bit fields".to_string())]);
        assert_eq!(got.losses, [("radix".to_string(), 1)]);
        // The report is kept with the pack, not only shown once.
        let source = got.pack.source.as_ref().unwrap();
        assert_eq!(source.format, "WinOLS KP 839");
        assert_eq!((source.skipped[0].name.as_str(), source.skipped[0].reason.as_str()), ("Bits", "bit fields"));
        assert_eq!((source.losses[0].what.as_str(), source.losses[0].count), ("radix", 1));
        let (_, second) = prepare(Converted { pack: copy, ..receipt(508) }, "flash", 512).unwrap();
        assert_ne!(second.pack.pack_id, got.pack.pack_id);
    }

    #[test]
    fn converted_metadata_is_kept_but_not_a_claimed_project_owner() {
        let mut reply = receipt(100);
        reply.pack["owner"] = serde_json::json!("other-detector:Maps");
        reply.pack["author"] = serde_json::json!("Supplier");
        reply.pack["revision"] = serde_json::json!("3");
        reply.pack["source"] = serde_json::json!({"title":"Torque limits"});
        reply.pack["memory"] = serde_json::json!({"regions":[{"fileOffset":0,"cpuAddress":32768,"length":512}]});
        let (_, got) = prepare(reply, "flash", 512).unwrap();
        assert!(got.pack.owner.is_none());
        assert_eq!(got.pack.author, "Supplier");
        assert_eq!(got.pack.revision, "3");
        assert_eq!(got.pack.memory.unwrap().regions[0].cpu_address, 32768);
        assert_eq!(got.pack.source.unwrap().title, "Torque limits");
    }

    #[test]
    fn converted_definitions_must_fit_the_requested_element() {
        assert!(prepare(receipt(u64::MAX), "flash", 512).is_err());
        assert!(prepare(receipt(509), "flash", 512).is_err());
        assert!(prepare(receipt(100), "eprom", 512).is_err());
        let mut reply = receipt(100);
        reply.pack["maps"][0]["xAxis"]["source"] = serde_json::json!({"kind":"fixed", "values":[5]});
        assert!(prepare(reply, "flash", 512).is_err());
    }

    #[test]
    fn converted_patches_come_in_checked_and_with_local_ids() {
        let patch = |element: &str, address: u64| {
            serde_json::json!({"patchId":"xdf-1", "name":"Immo off", "elementId":element,
            "entries":[{"address":address, "original":[1, 2], "patched":[0, 0]}]})
        };
        let mut reply = receipt(100);
        reply.pack["patches"] = serde_json::json!([patch("flash", 200)]);
        let (_, got) = prepare(reply, "flash", 512).unwrap();
        assert_eq!((got.pack.patches.len(), got.pack.patches[0].entries[0].address), (1, 200));
        assert_ne!(got.pack.patches[0].patch_id, "xdf-1");
        for bad in [patch("eprom", 200), patch("flash", 511)] {
            let mut reply = receipt(100);
            reply.pack["patches"] = serde_json::json!([bad]);
            assert!(prepare(reply, "flash", 512).is_err());
        }
    }

    #[test]
    fn symbols_are_noted_on_the_format_line() {
        let mut reply = receipt(100);
        reply.symbols = vec![serde_json::json!({"name":"nmot"}), serde_json::json!({"name":"rl"})];
        let (format, _) = prepare(reply, "flash", 512).unwrap();
        assert!(format.ends_with("2 symbols (measurements) came with it; the editor keeps symbols, but the service's list has no agreed form yet, so they were not added."), "{format}");
        // Nothing is made of the service's list: no symbol is guessed from it.
        assert!(prepare(receipt(100), "flash", 512).unwrap().1.pack.symbols.is_empty());
    }

    #[test]
    fn the_value_tables_symbols_and_fault_tables_of_the_converted_pack_itself_are_kept() {
        use le_core::faults::{FaultColumn, FaultRole, FaultTable};
        use le_core::symbols::{Inputs, Symbol};
        let build = |address: u64, table_at: u64| {
            let mut source = Pack::new("Torque", Origin::Imported);
            let mut map = MapDef::new("Load", "flash", 100, 2, 1, DataMode::U16HiLo);
            map.value_table = Some("gear".into());
            map.inputs = Inputs { x: Some("n".into()), ..Inputs::default() };
            source.maps.push(map);
            source.value_tables.push(le_core::valuetable::ValueTable::new("gear", "Gear"));
            source.symbols =
                vec![Symbol::ram("n", "Speed", 0xD000_0000, DataMode::U16HiLo), Symbol::file("t", "Temp", "flash", address, DataMode::U8)];
            source.fault_tables = vec![FaultTable::new(
                "f",
                "Faults",
                "flash",
                2,
                vec![FaultColumn::new("Code", FaultRole::Code, table_at, DataMode::U16HiLo)],
            )];
            serde_json::from_value::<Converted>(serde_json::json!({ "format":"KP", "pack":source, "skipped":[], "losses":[] })).unwrap()
        };
        let (_, got) = prepare(build(200, 300), "flash", 512).unwrap();
        assert_eq!((got.pack.value_tables.len(), got.pack.symbols.len(), got.pack.fault_tables.len()), (1, 2, 1));
        got.pack.validate().unwrap();
        assert!(prepare(build(512, 300), "flash", 512).unwrap_err().contains("symbol Temp"));
        assert!(prepare(build(200, 510), "flash", 512).unwrap_err().contains("fault table Faults"));
    }

    #[test]
    fn segments_are_bounded_in_both_spaces() {
        assert_eq!(address("A000:0:10\nB000:10:10", 32).unwrap(), Placement::Segments(vec![(0xa000, 0, 16), (0xb000, 16, 16)]));
        for bad in ["0:0:10\n1:10:10", "0:0:10\n20:F:10", "0:1:20", "0:0:0", "ffffffffffffffff:0:2", "ffffffffffffffff"] {
            assert!(address(bad, 32).is_err(), "{bad}");
        }
    }
}
