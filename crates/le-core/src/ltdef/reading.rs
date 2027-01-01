use super::*;

/// Compare a target with one file of the project. `bytes` are that file's
/// original bytes, for the checks; without them a check cannot be confirmed.
pub fn classify(target: &Target, element: &ElementInfo, bytes: Option<&[u8]>) -> Fit {
    if !target.sha256.is_empty() && element.sha256.eq_ignore_ascii_case(&target.sha256) {
        return Fit::Same;
    }
    let mut why = Vec::new();
    if target.length != element.length {
        why.push(format!("the definition is for a file of {} bytes; this one has {}", target.length, element.length));
    }
    for c in &target.checks {
        let Some(want) = unhex(&c.bytes) else { continue };
        let at = usize::try_from(c.address).ok();
        match bytes {
            None => why.push(format!("the bytes at 0x{:X} could not be checked", c.address)),
            Some(b) => match at.and_then(|a| b.get(a..a.checked_add(want.len())?)) {
                Some(have) if have == want.as_slice() => {}
                Some(have) => why.push(format!(
                    "at 0x{:X} this file has {} where the definition expects {}",
                    c.address,
                    hex(have).to_uppercase(),
                    c.bytes.to_uppercase()
                )),
                None => why.push(format!("0x{:X} is past the end of this file", c.address)),
            },
        }
    }
    if why.is_empty() { Fit::Fits } else { Fit::Different(why) }
}

/// Which file of `here` a target is for: the same hash, else the same length,
/// else the only file. `None` when there is no such file.
fn choose<'a>(target: &Target, here: &'a [ElementInfo]) -> Option<&'a ElementInfo> {
    here.iter()
        .find(|e| !target.sha256.is_empty() && e.sha256.eq_ignore_ascii_case(&target.sha256))
        .or_else(|| here.iter().find(|e| e.length == target.length))
        .or_else(|| (here.len() == 1).then(|| &here[0]))
}

/// Whether bytes look like a definition file (its first bytes), for telling it
/// from other files that are dropped on the window.
pub fn looks_like(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(400)]);
    let head = head.trim_start_matches('\u{feff}').trim_start();
    head.starts_with('{') && head.contains(&format!("\"{FORMAT}\""))
}

/// The features a file uses that its `requires` must name: `formula` when any
/// map or axis has one, `valueTables` when the file has the section (a table no
/// map names still counts: a reader must understand the section to keep it),
/// `symbols` when the file has the section or any map has `inputs`, and
/// `faultTables` when the file has the section, and rowsReversed for reversed stored rows.
pub fn required_features(file: &File) -> Vec<&'static str> {
    let mut out = Vec::new();
    if file.maps.iter().any(|m| m.formula.is_some() || m.x_axis.formula().is_some() || m.y_axis.formula().is_some()) {
        out.push("formula");
    }
    if !file.value_tables.is_empty() {
        out.push("valueTables");
    }
    if !file.symbols.is_empty() || file.maps.iter().any(|m| !m.inputs.is_empty()) {
        out.push("symbols");
    }
    if !file.fault_tables.is_empty() {
        out.push("faultTables");
    }
    if file.maps.iter().any(|m| m.rows_reversed) {
        out.push(ROWS_REVERSED);
    }
    if file.maps.iter().any(MapDef::has_axis_layout) {
        out.push("axisLayout");
    }
    if file.maps.iter().any(MapDef::has_source_metadata) {
        out.push("sourceMetadata");
    }
    if file.maps.iter().any(MapDef::has_cumulative_axes) {
        out.push("cumulativeAxes");
    }
    out
}

/// Read the container, apply the version rules (spec section 2) and type the
/// rest. Refuses: not JSON, not a definition, a missing or zero version, a
/// version older than [`OLDEST_MINOR_READ`], a newer major version, a `requires`
/// feature this build does not know. Accepts a newer minor version (with a
/// note) and ignores keys it does not know.
pub fn parse(bytes: &[u8]) -> Result<Parsed, String> {
    parse_from(bytes, OLDEST_MINOR_READ)
}

/// As [`parse`], for the document a conversion service or plugin answered
/// with. Which version 1.x they write is part of their protocol, so none is too
/// old. Never use it for a file.
pub fn parse_converted(bytes: &[u8]) -> Result<Parsed, String> {
    parse_from(bytes, 0)
}

pub(super) fn parse_from(bytes: &[u8], oldest_minor: u32) -> Result<Parsed, String> {
    if bytes.len() as u64 > crate::limits::MAX_DEFINITION_BYTES {
        return Err(format!(
            "the file is {} MiB, more than the {} MiB a definition may be",
            bytes.len() >> 20,
            crate::limits::MAX_DEFINITION_BYTES >> 20
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "the file is not UTF-8 text".to_string())?;
    let text = text.trim_start_matches('\u{feff}');
    let mut value: Value = serde_json::from_str(text).map_err(|e| format!("not valid JSON ({e})"))?;
    let Some(root) = value.as_object() else { return Err("this is not an LlandowEditor definition file".into()) };
    if root.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err("this is not an LlandowEditor definition file (its \"format\" is not \"ltdef\")".into());
    }
    let version = root.get("formatVersion").and_then(Value::as_object);
    let number = |k: &str| version.and_then(|v| v.get(k)).and_then(Value::as_u64);
    let major = match number("major") {
        Some(m) if m >= 1 => m,
        _ => return Err("it has no format version (\"formatVersion\" needs a \"major\" of 1 or more)".into()),
    };
    let minor = number("minor").unwrap_or(0);
    let by = root.get("writtenBy").and_then(|w| serde_json::from_value::<WrittenBy>(w.clone()).ok());
    let by_text = by.as_ref().map(|b| format!(", written by {b}")).unwrap_or_default();
    if major > u64::from(FORMAT_MAJOR) {
        return Err(format!(
            "it is format version {major}.{minor}{by_text}, made by a newer LlandowEditor; this one reads version {FORMAT_MAJOR}.x"
        ));
    }
    if minor < u64::from(oldest_minor) {
        return Err(format!(
            "it is format version {major}.{minor}{by_text}, from an older LlandowEditor; the oldest this one reads is version {FORMAT_MAJOR}.{oldest_minor}"
        ));
    }
    let requires: Vec<String> = match root.get("requires") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            a.iter().map(|f| f.as_str().map(str::to_string).ok_or("\"requires\" must be a list of names")).collect::<Result<_, _>>()?
        }
        Some(_) => return Err("\"requires\" must be a list of names".into()),
    };
    let unknown: Vec<&str> = requires.iter().map(String::as_str).filter(|f| !KNOWN_FEATURES.contains(f)).collect();
    if !unknown.is_empty() {
        let names = unknown.iter().map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join(", ");
        let planned = unknown.iter().all(|f| PLANNED_FEATURES.contains(f));
        return Err(format!(
            "it needs {names}, which this LlandowEditor {}; the file would be read wrongly",
            if planned { "does not read yet" } else { "does not know" }
        ));
    }
    let mut notes = Vec::new();
    if minor > u64::from(FORMAT_MINOR) {
        notes.push(format!(
            "This definition is format version {major}.{minor}{by_text}; this LlandowEditor reads {FORMAT_MAJOR}.{FORMAT_MINOR}. What it does not know is ignored."
        ));
    }
    // Checked above: a `null` is the same as no list.
    if let Some(o) = value.as_object_mut() {
        o.insert("requires".into(), Value::from(requires));
    }
    let file: File = serde_json::from_value(value).map_err(|e| format!("it is not readable ({e})"))?;
    if file.maps.iter().any(|m| m.rows_reversed) && (minor < 1 || !file.requires.iter().any(|f| f == ROWS_REVERSED)) {
        return Err("reversed stored rows need format 1.1 or later and \"rowsReversed\" in \"requires\"".into());
    }
    for (feature, used) in [
        ("axisLayout", file.maps.iter().any(MapDef::has_axis_layout)),
        ("sourceMetadata", file.maps.iter().any(MapDef::has_source_metadata)),
        ("cumulativeAxes", file.maps.iter().any(MapDef::has_cumulative_axes)),
    ] {
        if used && !file.requires.iter().any(|f| f == feature) {
            return Err(format!("the definition must list {feature} in requires"));
        }
    }
    Ok(Parsed { file, notes })
}

/// Read a definition file for a project whose files are `here` (the first is
/// the main one, and `original` its original bytes, for the target's checks).
///
/// The maps go on the file the target is for: the same hash, else the same
/// length, else the project's only file. A file that matches none of those and
/// has other files beside it is refused. The result says how well it matches
/// ([`Fit`]): the caller must make the user see a [`Fit::Different`] and
/// decide. Maps and patches that do not fit the file they land on are left out
/// and listed in `skipped`.
pub fn read(bytes: &[u8], here: &[ElementInfo], original: Option<&[u8]>) -> Result<Read, String> {
    place(parse(bytes)?, here, original)
}

/// As [`read`], for the document a conversion service or plugin answered with
/// (see [`parse_converted`]).
pub fn read_converted(bytes: &[u8], here: &[ElementInfo], original: Option<&[u8]>) -> Result<Read, String> {
    place(parse_converted(bytes)?, here, original)
}

fn place(Parsed { file, notes }: Parsed, here: &[ElementInfo], original: Option<&[u8]>) -> Result<Read, String> {
    if here.is_empty() {
        return Err("the project has no file to put the maps on".into());
    }
    let Some(element) = choose(&file.target, here) else {
        let ours: Vec<String> =
            here.iter().map(|e| format!("{} ({} bytes)", if e.name.is_empty() { &e.element_id } else { &e.name }, e.length)).collect();
        return Err(format!(
            "the definition is for a file of {} bytes and none of this project's files is that: {}",
            file.target.length,
            ours.join(", ")
        ));
    };
    if let Some(m) = &file.memory {
        m.validate()?;
    }
    for c in &file.target.checks {
        if unhex(&c.bytes).is_none_or(|b| b.is_empty()) {
            return Err(format!("the check at 0x{:X} is not hex bytes", c.address));
        }
    }
    let main = here.first().is_some_and(|e| e.element_id == element.element_id);
    let fit = classify(&file.target, element, original.filter(|_| main));
    let placement = Placement { element_id: element.element_id.clone(), element_name: element.name.clone(), fit };

    let d = &file.definition;
    let mut pack = Pack::new(&d.name, Origin::Imported);
    if !d.id.is_empty() {
        pack.pack_id = d.id.clone();
    }
    if !d.created_at.is_empty() {
        pack.created_at = d.created_at.clone();
    }
    pack.language = d.language.clone();
    pack.description = d.description.clone();
    pack.author = d.author.clone();
    pack.licence = d.licence.clone();
    pack.revision = d.revision.clone();
    pack.modified_at = d.modified_at.clone();
    pack.source = d.source.clone().filter(|s| !s.is_empty());
    // Which provider converted a definition is the editor's own record of what it did: a file cannot claim it.
    if let Some(s) = &mut pack.source {
        s.converter = None;
    }
    pack.memory = file.memory.clone().filter(|m| !m.is_empty());
    pack.folders = file.folders.clone();
    pack.maps = file.maps;
    pack.value_tables = file.value_tables;
    // A file has no `elementId` on these: whatever it says is ignored, and the
    // ones that are in the file are put on the target below.
    pack.symbols = file.symbols;
    pack.fault_tables = file.fault_tables;
    for s in &mut pack.symbols {
        s.element_id.clear();
    }
    for t in &mut pack.fault_tables {
        t.element_id.clear();
    }
    pack.patches = file.patches;
    // A formula replaces the file's factor and offsets: bring them to the line
    // it is nearest to, as the pack keeps them.
    pack.sync_linear_fits();
    pack.validate()?;
    if let Some(m) = pack.maps.iter().find(|m| !crate::project::is_safe_id(&m.map_id)) {
        return Err(format!("map \"{}\" has an ID that is not valid", m.name));
    }

    let len = usize::try_from(element.length).unwrap_or(usize::MAX);
    let mut skipped = Vec::new();
    let mut maps = Vec::with_capacity(pack.maps.len());
    for mut m in std::mem::take(&mut pack.maps) {
        m.element_id = element.element_id.clone();
        match m.validate(len) {
            Ok(()) => maps.push(m),
            Err(why) => skipped.push((m.name.clone(), why)),
        }
    }
    pack.maps = maps;
    // `file` symbols and fault tables are on the target; one that does not lie
    // inside it is left out, and listed like a map. A map's `inputs` that named
    // a symbol left out are cleared (the map itself is kept).
    let mut gone: Vec<String> = Vec::new();
    let mut symbols = Vec::with_capacity(pack.symbols.len());
    for mut s in std::mem::take(&mut pack.symbols) {
        if s.kind == crate::symbols::SymbolKind::File {
            s.element_id = element.element_id.clone();
        }
        match s.validate_in(len) {
            Ok(()) => symbols.push(s),
            Err(why) => {
                let users = pack.maps.iter().filter(|m| m.inputs.names(&s.id)).count();
                let note = match users {
                    0 => String::new(),
                    1 => " (1 map named it as an input; that input is cleared)".to_string(),
                    n => format!(" ({n} maps named it as an input; those inputs are cleared)"),
                };
                skipped.push((format!("symbol {}", s.name), format!("{why}{note}")));
                gone.push(s.id.clone());
            }
        }
    }
    pack.symbols = symbols;
    for m in &mut pack.maps {
        if m.inputs.named().any(|(_, id)| gone.iter().any(|g| g == id)) {
            m.inputs = m.inputs.mapped(|id| (!gone.iter().any(|g| g == id)).then(|| id.to_string()));
        }
    }
    let mut tables = Vec::with_capacity(pack.fault_tables.len());
    for mut t in std::mem::take(&mut pack.fault_tables) {
        t.element_id = element.element_id.clone();
        match t.validate_in(len) {
            Ok(()) => tables.push(t),
            Err(why) => skipped.push((format!("fault table {}", t.name), why)),
        }
    }
    pack.fault_tables = tables;
    let mut patches = Vec::with_capacity(pack.patches.len());
    for mut p in std::mem::take(&mut pack.patches) {
        p.element_id = element.element_id.clone();
        match p.validate(len) {
            Ok(()) => patches.push(p),
            Err(why) => skipped.push((format!("patch {}", p.name), why)),
        }
    }
    pack.patches = patches;
    Ok(Read { imported: Imported { pack, skipped, losses: Vec::new(), differing: Vec::new() }, placement, notes, target: file.target })
}

/// Give the pack a new ID if `pack_taken` says its own is in use, and each map
/// whose ID `map_taken` says is in use a new one, so it can be added as a new
/// pack beside those already there (DEF-2: an ID is never reused).
pub fn renew_ids(pack: &mut Pack, pack_taken: impl Fn(&str) -> bool, map_taken: impl Fn(&str) -> bool) {
    if pack_taken(&pack.pack_id) {
        pack.pack_id = crate::maps::new_id();
    }
    for m in &mut pack.maps {
        if map_taken(&m.map_id) {
            m.map_id = crate::maps::new_id();
        }
    }
}

/// Keep what an importer reported with the pack, so the report is not shown
/// once and lost (`Pack::source`). `format` is what the file was ("WinOLS CSV",
/// "WinOLS KP 839"); `file_name` is the file's name.
pub fn record_source(pack: &mut Pack, format: &str, file_name: &str, skipped: &[(String, String)], losses: &[(String, usize)]) {
    let mut s = pack.source.take().unwrap_or_default();
    s.format = format.to_string();
    s.file_name = file_name.to_string();
    s.imported_at = now_utc();
    s.losses = losses.iter().map(|(what, count)| crate::maps::SourceLoss { what: what.clone(), count: *count }).collect();
    s.skipped = skipped.iter().map(|(name, reason)| crate::maps::SourceSkip { name: name.clone(), reason: reason.clone() }).collect();
    pack.source = Some(s);
}

pub(super) fn trimmed(s: Option<&String>) -> Option<&str> {
    s.map(|s| s.trim()).filter(|s| !s.is_empty())
}
