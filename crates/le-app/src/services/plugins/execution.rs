//! Shared command worker. Both paths resolve an immutable command identity
//! against the checked module and current grant before touching the image.

use super::*;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) struct CommandKey {
    pub id: String,
    pub hash: String,
    pub command: String,
}

impl CommandKey {
    pub fn new(found: &Found, command: &str) -> Self {
        Self { id: found.id(), hash: found.hash.clone(), command: command.to_owned() }
    }

    pub(super) fn resolve<'a>(&self, manager: &'a PluginManager) -> Option<(&'a Found, &'a le_ext::Manifest)> {
        manager.found.iter().find_map(|f| {
            let m = f.manifest.as_ref().ok()?;
            (f.hash == self.hash && m.id == self.id).then_some((f, m))
        })
    }
}

pub(super) enum Request<'a> {
    Manual {
        params: &'a BTreeMap<String, String>,
        on_selection: bool,
    },
    /// An explicit map search. Only detector commands may use this path.
    /// Find maps types nothing and searches the whole file. Structural scan
    /// hands over what the user typed and searches the selection.
    Scan {
        typed: Option<&'a BTreeMap<String, String>>,
        on_selection: bool,
    },
}

/// Dropping a run disconnects its reply. Plugin workers also observe a
/// cancellation flag, as do account extension jobs.
pub(super) enum Worker {
    Plugin(Arc<AtomicBool>),
    Native(Arc<AtomicBool>),
}

impl Drop for Worker {
    fn drop(&mut self) {
        let (Self::Plugin(cancel) | Self::Native(cancel)) = self;
        {
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

/// Losing a selection must never expand a request to the entire file.
fn input_ranges(grid: &HexGrid, selection: bool) -> Result<Vec<std::ops::Range<usize>>, String> {
    if selection {
        if !grid.has_selection() {
            return Err("Select the bytes to run on or choose the whole file.".into());
        }
        Ok(grid.full_selection().ranges(&grid.layout()))
    } else {
        Ok(vec![0..grid.image.len()])
    }
}

impl PluginManager {
    /// The WASM ABI exposes map providers as detector commands. The old
    /// offer-on-open preference does not grant rights or start a search.
    fn scan_capabilities(&self, found: &Found, manifest: &le_ext::Manifest) -> Option<BTreeSet<Capability>> {
        if !manifest.commands.iter().any(|c| c.kind == Kind::Detector)
            || !matches!(self.loaded.get(&found.hash), Some(Ok(module)) if module.hash == found.hash && module.manifest.id == manifest.id)
        {
            return None;
        }
        let Status::Granted(caps) = self.grants.status_for(manifest, &found.hash) else { return None };
        (caps.contains(&Capability::MapsPropose) && self.env.state_of(manifest, &caps).is_ready()).then_some(caps)
    }

    pub(super) fn has_scan_command(&self) -> bool {
        self.found.iter().any(|f| f.manifest.as_ref().is_ok_and(|m| self.scan_capabilities(f, m).is_some()))
    }

    pub(super) fn scan_commands(&self) -> Vec<DetectOption> {
        let mut options = Vec::new();
        for found in &self.found {
            let Ok(manifest) = &found.manifest else { continue };
            let Some(caps) = self.scan_capabilities(found, manifest) else { continue };
            for command in manifest.commands.iter().filter(|c| c.kind == Kind::Detector) {
                options.push(DetectOption {
                    id: format!("wasm:{}/{}", manifest.id, command.id),
                    name: command.title.clone(),
                    label: format!("{} — {} {}", command.title, manifest.name, manifest.version),
                    pack: command.pack_name(&manifest.name),
                    identification: false,
                    // The interface has handed a run its ranges since revision 1.
                    selection: true,
                    online: caps.contains(&Capability::Net),
                    command: Some(CommandKey::new(found, &command.id)),
                });
            }
        }
        options
    }

    pub(super) fn scan_command_valid(&self, key: &CommandKey) -> bool {
        key.resolve(self).is_some_and(|(found, manifest)| {
            manifest.command(&key.command).is_some_and(|c| c.kind == Kind::Detector) && self.scan_capabilities(found, manifest).is_some()
        })
    }

    pub(super) fn launch_detector_command(
        &self,
        ctx: &egui::Context,
        key: &CommandKey,
        grid: &HexGrid,
        project: &Project,
    ) -> Result<Running, String> {
        self.launch(ctx, key, Request::Scan { typed: None, on_selection: false }, grid, Some(project))
    }

    /// Structural scan with a detector command: the values typed in the sheet,
    /// on the selection. A lost selection is refused, never widened to the file.
    pub(super) fn launch_detector_on_selection(
        &self,
        ctx: &egui::Context,
        key: &CommandKey,
        typed: &BTreeMap<String, String>,
        grid: &HexGrid,
        project: &Project,
    ) -> Result<Running, String> {
        self.launch(ctx, key, Request::Scan { typed: Some(typed), on_selection: true }, grid, Some(project))
    }

    pub(super) fn detector_run(
        &self,
        ctx: &egui::Context,
        grid: &HexGrid,
        project: Option<&Project>,
        detector: Arc<dyn MapDetector>,
        params: BTreeMap<String, String>,
        on_selection: bool,
    ) -> Result<Running, String> {
        let info = detector.info();
        let ranges = input_ranges(grid, on_selection)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let scan = le_services::detect::ScanContext {
            element: project
                .filter(|p| p.active_index() == grid.element_index)
                .map(Project::active_element)
                .ok_or("Open a project to scan an element.")?
                .element_id
                .clone(),
            cursor: grid.cursor,
            signed: grid.view.signed,
            storage: match grid.view.mode {
                le_core::DataMode::U8 => Storage::U8,
                le_core::DataMode::U16LoHi => Storage::U16LoHi,
                le_core::DataMode::U16HiLo => Storage::U16HiLo,
                le_core::DataMode::U32LoHi => Storage::U32LoHi,
                le_core::DataMode::U32HiLo => Storage::U32HiLo,
                le_core::DataMode::F32LoHi => Storage::F32LoHi,
                le_core::DataMode::F32HiLo => Storage::F32HiLo,
            },
            retain_inputs: true,
            cancelled: cancel.clone(),
        };
        let image = grid.image.data().to_vec();
        let ecu = project.map(|p| facts_of(&ecu_of(p))).unwrap_or_default();
        let rx = Background::spawn(ctx, "detector", move || {
            let started = std::time::Instant::now();
            let input = DetectInput { image: &image, ranges: &ranges, ecu: &ecu, params: &params };
            let name = detector.info().name;
            match crate::services::extensions::inside(|| detector.detect_for(&input, &scan)) {
                Ok(answer) => answer.map(|out| run_output(out, started.elapsed())).map_err(|e| format!("{name} could not run: {e}")),
                Err(_) => Err(format!("{name} stopped after an internal error; nothing was changed.")),
            }
        });
        let command = detector_command(&info);
        let label = format!("{}: {}", info.name, command.title);
        Ok(Running {
            rx,
            worker: Worker::Native(cancel),
            label,
            plugin_id: info.id.into(),
            plugin_name: info.name.into(),
            command,
            source: RunSource::capture(grid, project, self, None, false),
            maps: Vec::new(),
        })
    }

    pub(super) fn launch(
        &self,
        ctx: &egui::Context,
        key: &CommandKey,
        request: Request<'_>,
        grid: &HexGrid,
        project: Option<&Project>,
    ) -> Result<Running, String> {
        let (_, manifest) = key.resolve(self).ok_or("The plugin changed. Check the plugins folder again.")?;
        let loaded = self.loaded.get(&key.hash).ok_or("The plugin is still being checked.")?.clone()?;
        let command = manifest.command(&key.command).ok_or("Unknown plugin command.")?.clone();
        let Status::Granted(caps) = self.grants.status_for(manifest, &key.hash) else {
            return Err("Enable this plugin before running it.".into());
        };
        let (params, selection) = match request {
            Request::Manual { params, on_selection } => {
                if command.kind == Kind::Detector {
                    return Err("Use Find maps to run map detectors.".into());
                }
                (params.clone(), on_selection)
            }
            Request::Scan { typed, on_selection } => {
                if !project.is_some_and(|p| p.is_writable() && p.active_index() == grid.element_index) || !self.scan_command_valid(key) {
                    return Err("This map detector is no longer available for this project.".into());
                }
                // A typed value counts for a declared id only. The rest take their defaults.
                let value = |p: &Param| typed.and_then(|t| t.get(&p.id)).unwrap_or(&p.default).clone();
                (command.params.iter().map(|p| (p.id.clone(), value(p))).collect(), on_selection)
            }
        };
        let detector = command.kind == Kind::Detector;
        let ranges = input_ranges(grid, selection)?;
        // A search of the selection may only answer for the selection.
        let searched = (detector && selection).then(|| ranges.clone());
        let reads_maps = caps.contains(&Capability::MapsRead);
        let (maps, selected_map) = if reads_maps { open_maps(grid, project) } else { (Vec::new(), None) };
        let bytes = grid.image.data().to_vec();
        let baseline = grid.image.baseline().to_vec();
        let cursor = grid.cursor;
        let ecu = project.map(ecu_of).unwrap_or_default();
        let cancel = Arc::new(AtomicBool::new(false));
        let (host, grants, c) = (self.host().clone(), self.grants.clone(), cancel.clone());
        let env = self.env.clone();
        let m = manifest.clone();
        let command_id = command.id.clone();
        let input_maps = maps.clone();
        let rx = Background::spawn(ctx, "plugin", move || -> Result<RunOutput, String> {
            let env = env.env_for(&m, &caps).map_err(|e| format!("{}: {e}", m.name))?;
            if let Some(why) = env.state.message() {
                return Err(why.to_owned());
            }
            let image = Image::with_baseline(baseline, bytes).ok_or("The image and its baseline have different lengths.")?;
            let input = RunInput {
                command: command_id,
                params,
                image: Arc::new(image),
                ranges,
                selection,
                cursor,
                maps: input_maps,
                selected_map,
                ecu,
                env,
            };
            let result = host.run(&loaded, &grants, input, c).map_err(|e| e.to_string())?;
            if !detector && !result.maps.is_empty() {
                return Err("Standalone plugin commands cannot import map definitions. Use Find maps.".into());
            }
            if let Some(searched) = &searched
                && !result.maps.iter().all(|map| usize::try_from(map.address).is_ok_and(|at| searched.iter().any(|r| r.contains(&at))))
            {
                return Err(format!("{} proposed a map outside the selection. Nothing was changed.", m.name));
            }
            Ok(result)
        });
        let label = if command.title == manifest.name { manifest.name.clone() } else { format!("{}: {}", manifest.name, command.title) };
        Ok(Running {
            rx,
            worker: Worker::Plugin(cancel),
            label,
            plugin_id: manifest.id.clone(),
            plugin_name: manifest.name.clone(),
            command,
            source: RunSource::capture(grid, project, self, Some(&manifest.id), reads_maps),
            maps,
        })
    }
}

impl Running {
    pub(super) fn is_native(&self) -> bool {
        matches!(self.worker, Worker::Native(_))
    }

    pub(super) fn result(&self) -> Option<Result<RunOutput, String>> {
        self.rx.answer(if self.is_native() {
            "The detector ended without an answer."
        } else {
            "The plugin crashed: the plugin thread ended without an answer"
        })
    }

    pub(super) fn into_preview(self, out: RunOutput, grid: &HexGrid, project: Option<&Project>, console: &mut Vec<String>) -> Preview {
        console.extend(out.log.iter().map(|l| format!("  {l}")));
        let edit = (!out.bytes.is_empty() || !out.values.is_empty())
            .then(|| le_ext::proposals::edit_proposal(&out, &grid.image, &self.maps, &self.label));
        let element = project.map(|p| p.active_element().element_id.clone()).unwrap_or_default();
        let (maps, bad) = le_ext::proposals::detected_definitions(&out, &element, &grid.image, &self.plugin_id);
        let stats = if self.is_native() {
            format!("{:.2} s", out.elapsed.as_secs_f64())
        } else {
            format!("{:.2} s, {} fuel", out.elapsed.as_secs_f64(), out.fuel_used)
        };
        Preview {
            label: self.label,
            plugin_id: self.plugin_id,
            plugin_name: self.plugin_name,
            command: self.command,
            element,
            source: self.source,
            edit,
            maps,
            bad,
            stats,
            row_choices: BTreeSet::new(),
            review_generation: None,
        }
    }
}

impl Preview {
    pub(super) fn is_empty(&self) -> bool {
        self.edit.is_none() && self.maps.is_empty() && self.bad.is_empty()
    }

    pub(super) fn definitions(&self, before: Option<Pack>, after: Pack, summary: String) -> Definitions {
        Definitions {
            label: format!("{}: {summary}", self.label),
            changes: vec![PackChange { pack_id: after.pack_id.clone(), before, after: Some(after) }],
        }
    }
}
