//! File associations are by basename only. Metadata must never direct a file
//! read outside the recording folder or the caller's explicit attachment set.
use super::{
    Import, MAX_FILE, Options, decode,
    detect::{Plan, detect, key, reader},
    read,
    text::{self, utc},
};
use le_telemetry::{Channel, Gap, Mark};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

const MAX_META: usize = 16 * 1024 * 1024;

pub(crate) struct Files<'a> {
    root: &'a Path,
    sidecars: Option<&'a [PathBuf]>,
}
fn name(path: &Path) -> &str {
    path.file_name().and_then(|s| s.to_str()).unwrap_or_default()
}
fn stem(path: &Path) -> &str {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or_default()
}
fn field<'a>(obj: &'a Value, k: &str) -> &'a str {
    obj[k].as_str().unwrap_or_default()
}
fn array<'a>(obj: &'a Value, k: &str) -> &'a [Value] {
    obj[k].as_array().map(Vec::as_slice).unwrap_or_default()
}
fn load_meta(p: &Path) -> Result<Value, String> {
    let data = read(p, MAX_META, false)?;
    serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data)).map_err(|e| e.to_string())
}
impl<'a> Files<'a> {
    pub fn new(primary: &'a Path, sidecars: Option<&'a [PathBuf]>) -> Self {
        Self { root: primary.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")), sidecars }
    }
    fn find(&self, s: &str) -> Option<PathBuf> {
        if s.is_empty() || s.contains(['/', '\\', ':']) || name(Path::new(s)) != s {
            return None;
        }
        if let Some(files) = self.sidecars {
            return files.iter().find(|p| name(p).eq_ignore_ascii_case(s)).cloned();
        }
        let p = self.root.join(s);
        p.symlink_metadata().ok()?.is_file().then_some(p)
    }
    pub fn primary(&self, path: &Path) -> Result<PathBuf, String> {
        let fname = name(path);
        for suffix in [".meta.json", ".manifest.csv", ".channels.csv"] {
            if let Some(base) = fname.strip_suffix(suffix) {
                if let Some(primary) = self.find(&format!("{base}.csv")) {
                    return Ok(primary);
                }
                if suffix == ".channels.csv" {
                    break;
                }
                return Err(format!("Could not find {base}.csv beside {fname}"));
            }
        }
        Ok(path.into())
    }

    pub fn dyno(&self, import: &mut Import, path: &Path, content: &str, plan: &Plan, o: &Options) -> Result<(), String> {
        let base = stem(path).strip_suffix(".channels").unwrap_or(stem(path));
        let manifest = self.find(&format!("{base}.manifest.csv"));
        if let Some(file) = manifest {
            let bytes = read(&file, MAX_META, false)?;
            let (data, _) = decode(&bytes)?;
            let mut rows = reader(&data, b',').into_records();
            let header = rows.next().ok_or("Empty recording manifest")?.map_err(|e| e.to_string())?;
            let keys: Vec<_> = header.iter().map(str::to_owned).collect();
            let fields = text::Fields::new(&keys, &Options::default());
            let run = header.iter().position(|s| key(s) == "runid");
            for row in rows {
                let row = row.map_err(|e| e.to_string())?;
                if let Some(id) = run.and_then(|i| row.get(i)) {
                    text::check_run(import, id)?
                }
                fields.register(import, &row)?;
            }
        }
        text::parse(import, plan, content, o, false)?;
        if plan.info.layout == super::Layout::Wide
            && let Some(file) = self.find(&format!("{base}.channels.csv"))
        {
            let bytes = read(&file, MAX_FILE, false)?;
            let (data, _) = decode(&bytes)?;
            let options = Options::default();
            let other = detect(&file, &data, &options)?;
            if other.info.format != super::DYNO_CSV || other.info.layout != super::Layout::Long {
                return Err("Invalid channel companion file for the dynamometer CSV.".into());
            }
            text::parse(import, &other, &data, &options, false)?;
        }
        if stem(path).ends_with("_live-data") {
            import.log.warnings.push(
                "Live data exports can hold previous values. Use the live-data-samples file for the original channel timestamps.".into(),
            );
        }
        Ok(())
    }
    fn continuations(&self) -> HashMap<String, Vec<PathBuf>> {
        let metas: Vec<_> = match self.sidecars {
            Some(files) => files.iter().filter(|p| name(p).ends_with(".meta.json")).take(512).cloned().collect(),
            None => std::fs::read_dir(self.root)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()) && name(&entry.path()).ends_with(".meta.json"))
                .take(512)
                .map(|entry| entry.path())
                .collect(),
        };
        let mut map = HashMap::<String, Vec<PathBuf>>::new();
        let mut budget = 32 * 1024 * 1024_u64;
        for path in metas {
            let Ok(meta) = path.metadata() else { continue };
            if meta.len() > budget || meta.len() > MAX_META as u64 {
                continue;
            }
            budget -= meta.len();
            if let Ok(obj) = load_meta(&path)
                && let Some(prev) = obj["continuesFrom"].as_str()
                && let Some(next) = self.find(&format!("{}.csv", name(&path).trim_end_matches(".meta.json")))
            {
                map.entry(prev.to_ascii_lowercase()).or_default().push(next);
            }
        }
        map
    }
    fn chain(&self, path: &Path, import: &mut Import) -> Vec<PathBuf> {
        let mut files = vec![path.to_owned()];
        let mut seen = HashSet::from([name(path).to_ascii_lowercase()]);
        while files.len() < 100 {
            let Some(meta) = self.find(&format!("{}.meta.json", stem(&files[0]))).and_then(|p| load_meta(&p).ok()) else {
                break;
            };
            let Some(prev) = meta["continuesFrom"].as_str() else {
                break;
            };
            if !prev.to_ascii_lowercase().ends_with(".csv") || !seen.insert(prev.to_ascii_lowercase()) {
                import.log.warnings.push("Invalid or circular LT Nexus continuation.".into());
                break;
            }
            let Some(file) = self.find(prev) else {
                import.log.warnings.push("An earlier LT Nexus segment is missing or outside this bundle.".into());
                break;
            };
            files.insert(0, file);
        }
        let next = self.continuations();
        while files.len() < 100 {
            let Some(choices) = next.get(&name(files.last().unwrap()).to_ascii_lowercase()) else {
                break;
            };
            if choices.len() != 1 || !seen.insert(name(&choices[0]).to_ascii_lowercase()) {
                import.log.warnings.push("Stopped at a circular or ambiguous LT Nexus continuation.".into());
                break;
            }
            files.push(choices[0].clone());
        }
        if files.len() == 100 {
            import.log.warnings.push("Reached the 100-file LT Nexus continuation limit.".into());
        }
        files
    }

    pub fn nexus(&self, import: &mut Import, path: &Path, content: &str, plan: &Plan, o: &Options) -> Result<(), String> {
        let chain = self.chain(path, import);
        let mut stopped = None;
        let mut reason = String::new();
        for csv in &chain {
            let mut meta = Value::Null;
            if let Some(p) = self.find(&format!("{}.meta.json", stem(csv))) {
                match load_meta(&p) {
                    Ok(m) => meta = m,
                    Err(e) => import.log.warnings.push(format!("Could not read {}: {e}", name(&p))),
                }
            }
            metadata(import, &meta)?;
            let has_marks = meta["marks"].is_array();
            let (first, last) = if csv == path {
                text::parse(import, plan, content, o, has_marks)?
            } else {
                let bytes = read(csv, MAX_FILE, false)?;
                let (text, _) = decode(&bytes)?;
                let next = detect(csv, &text, o)?;
                if next.info.format != "LT Nexus" {
                    return Err(format!("{} is not an LT Nexus recording", name(csv)));
                }
                text::parse(import, &next, &text, o, has_marks)?
            };
            if !first.is_finite() {
                continue;
            }
            if let Some(start) = stopped
                && start < first
            {
                import.log.gaps.push(Gap {
                    start,
                    end: first,
                    reason: if reason.is_empty() { "Recording continued".into() } else { reason.clone() },
                });
            }
            for gap in array(&meta, "interruptions") {
                if let Some(start) = utc(field(gap, "fromUtc")) {
                    let end = utc(field(gap, "toUtc")).unwrap_or(last);
                    import.log.gaps.push(Gap { start, end, reason: field(gap, "detail").into() });
                }
            }
            stopped = utc(field(&meta["interrupted"], "atUtc")).or(Some(last));
            reason = field(&meta["interrupted"], "detail").into();
        }
        Ok(())
    }
}

fn metadata(import: &mut Import, meta: &Value) -> Result<(), String> {
    if let Some(start) = utc(field(meta, "startedUtc")) {
        import.log.start_utc.get_or_insert(start);
    }
    let dropped = meta["droppedSamples"].as_u64().or_else(|| field(meta, "droppedSamples").parse().ok()).unwrap_or(0);
    import.log.dropped = import.log.dropped.saturating_add(dropped);
    for mark in array(meta, "marks") {
        if let Some(t) = utc(field(mark, "atUtc")) {
            let label = field(mark, "label");
            import.log.marks.push(Mark { t, label: if label.is_empty() { "Mark" } else { label }.into() });
        }
    }
    let mut sources = HashMap::new();
    for src in array(meta, "sources") {
        for id in array(src, "channels").iter().filter_map(Value::as_str) {
            sources.insert(id, field(src, "name"));
        }
    }
    for record in array(meta, "channels") {
        let id = field(record, "id");
        if id.is_empty() {
            continue;
        }
        let states = array(record, "states")
            .iter()
            .filter_map(|s| {
                let value = s["value"].as_f64().or_else(|| text::number(field(s, "value"), false))?;
                Some((value, field(s, "label").into()))
            })
            .collect();
        let channel = if let Some(ch) = import.log.channels.iter_mut().find(|c| c.id == id) {
            ch
        } else {
            let idx = import.channel(Channel { id: id.into(), ..Default::default() })?;
            &mut import.log.channels[idx]
        };
        let unit = field(record, "unit");
        if !channel.unit.is_empty() && !unit.is_empty() && channel.unit != unit {
            return Err(format!("LT Nexus channel {id} changes unit between recordings"));
        }
        let source = sources.get(id).copied().unwrap_or_else(|| field(&meta["module"], "name"));
        let name = field(record, "name");
        channel.name = if name.is_empty() { id } else { name }.into();
        channel.source = if source.is_empty() { "LT Nexus" } else { source }.into();
        if !unit.is_empty() {
            channel.unit = unit.into()
        }
        channel.states = states;
    }
    Ok(())
}
