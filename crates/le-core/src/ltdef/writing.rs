use super::*;

/// The target for one file of a project, from what the project knows: the
/// file itself, the project's ECU properties, the saved identification (its
/// `result`, if any) and the CPU profile. What is not known is left out; the
/// user's own entries come before the identification's.
///
/// `checks` are not filled in: nothing in the project says which bytes
/// identify the file, and the hash already does.
pub fn target_of(manifest: &Manifest, element_id: &str, identity: Option<&Value>) -> Option<Target> {
    use crate::index::keys;
    let e = manifest.elements.iter().find(|e| e.element_id == element_id)?;
    let ident = identity.filter(|v| v.get("status").and_then(Value::as_str) == Some("matched")).and_then(|v| v.get("identity"));
    let from_id = |k: &str| ident.and_then(|i| i.get(k)).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let prop = |k: &str| trimmed(manifest.properties.get(k));
    let pick = |p: Option<&str>, i: Option<&str>| p.or(i).unwrap_or("").to_string();
    let processor = pick(prop(keys::PROCESSOR), from_id("processor"));
    let processor =
        if processor.is_empty() { manifest.cpu_profile.as_ref().map(|c| c.name.trim().to_string()).unwrap_or_default() } else { processor };
    let mut part_numbers = Vec::new();
    if let Some(n) = prop(keys::ECU_VEHICLE_NUMBER).or(from_id("vehicleNumber")) {
        part_numbers.push(n.to_string());
    }
    Some(Target {
        name: e.name.clone(),
        length: e.length,
        sha256: e.sha256.clone(),
        byte_order: manifest
            .cpu_profile
            .as_ref()
            .map(|c| match c.byte_order {
                crate::project::ByteOrder::Big => "big",
                crate::project::ByteOrder::Little => "little",
            })
            .unwrap_or("")
            .to_string(),
        ecu: Ecu {
            maker: pick(prop(keys::ECU_MAKER), from_id("maker")),
            family: pick(None, from_id("family")),
            model: pick(prop(keys::ECU_MODEL), from_id("model")),
            processor,
        },
        hardware_number: pick(prop(keys::ECU_HARDWARE), from_id("hardware")),
        software_number: pick(prop(keys::ECU_SOFTWARE), from_id("software")),
        software_version: pick(prop(keys::ECU_SOFTWARE_VERSION), None),
        part_numbers,
        checks: Vec::new(),
    })
}

fn region_name(kind: RegionKind) -> &'static str {
    match kind {
        RegionKind::Flash => "Flash",
        RegionKind::Calibration => "Calibration",
        RegionKind::Code => "Code",
        RegionKind::Ram => "RAM",
        RegionKind::CalRam => "Calibration RAM",
        RegionKind::Eeprom => "EEPROM",
        RegionKind::CpuInternal => "CPU internal",
        RegionKind::Io => "I/O",
        RegionKind::Other => "Other",
    }
}

/// The address mapping a project's file has: its image-backed regions as
/// `regions` (only when file offsets and processor addresses differ; a file
/// whose addresses are its offsets says nothing), and its RAM and calibration
/// RAM regions as `ram`. Other regions without bytes (I/O, CPU internal) have
/// no place in the file and are left out.
pub fn memory_of(element: &Element) -> Memory {
    fn image(r: &crate::project::Region) -> Option<(u64, &crate::project::Region)> {
        match r.backing {
            Backing::Image { offset, .. } => Some((offset, r)),
            Backing::None { .. } => None,
        }
    }
    let mapped = element.regions.iter().filter_map(image).any(|(offset, r)| offset != r.start);
    let regions = if mapped {
        element
            .regions
            .iter()
            .filter_map(image)
            .map(|(offset, r)| MemoryRegion {
                name: region_name(r.kind).into(),
                file_offset: offset,
                cpu_address: r.start,
                length: r.length,
            })
            .collect()
    } else {
        Vec::new()
    };
    let ram = element
        .regions
        .iter()
        .filter(|r| matches!(r.backing, Backing::None { .. }) && matches!(r.kind, RegionKind::Ram | RegionKind::CalRam))
        .map(|r| RamRange { name: region_name(r.kind).into(), cpu_address: r.start, length: r.length })
        .collect();
    Memory { regions, ram }
}

/// What a definition exports of a pack: the whole pack's confirmed maps and its
/// patches, or only the maps in `only`, with the folders they sit in and no
/// patches. Potential maps (found by a detector, not yet confirmed) are
/// exported only when named in `only`, and are then ordinary maps. `owner` and
/// `dismissed` are the project's business and never leave it.
pub fn selection(pack: &Pack, only: Option<&[String]>) -> Pack {
    let mut p = crate::pack_io::subset(pack, only);
    p.owner = None;
    p.dismissed.clear();
    if only.is_none() {
        p.maps.retain(|m| !m.potential);
    }
    for m in &mut p.maps {
        m.potential = false;
    }
    p
}

/// The pack (or the maps in `only`) as a definition file for `target`.
/// `memory` is what the project knows of the address mapping ([`memory_of`]);
/// where it says nothing the pack's own (from a file it was imported from) is
/// written instead.
pub fn write(pack: &Pack, only: Option<&[String]>, target: Target, memory: Option<Memory>) -> String {
    let p = selection(pack, only);
    let own = p.memory.clone().unwrap_or_default();
    let memory = memory.unwrap_or_default();
    let memory = Memory {
        regions: if memory.regions.is_empty() { own.regions } else { memory.regions },
        ram: if memory.ram.is_empty() { own.ram } else { memory.ram },
    };
    let mut file = File {
        format: FORMAT.into(),
        format_version: FormatVersion { major: FORMAT_MAJOR, minor: FORMAT_MINOR },
        requires: Vec::new(),
        written_by: Some(WrittenBy::current()),
        exported_at: now_utc(),
        definition: Definition {
            id: p.pack_id.clone(),
            name: p.name.clone(),
            description: p.description.clone(),
            author: p.author.clone(),
            licence: p.licence.clone(),
            revision: p.revision.clone(),
            created_at: p.created_at.clone(),
            modified_at: p.modified_at.clone(),
            language: p.language.clone(),
            source: p.source.clone().filter(|s| !s.is_empty()),
        },
        target,
        memory: (!memory.is_empty()).then_some(memory),
        folders: p.folders,
        maps: p.maps,
        value_tables: p.value_tables,
        symbols: p.symbols.into_iter().map(|s| Symbol { element_id: String::new(), ..s }).collect(),
        fault_tables: p.fault_tables.into_iter().map(|t| FaultTable { element_id: String::new(), ..t }).collect(),
        patches: p.patches,
    };
    file.requires = required_features(&file).into_iter().map(String::from).collect();
    serde_json::to_string_pretty(&file).expect("a definition always serialises")
}

/// Export a pack of a project as a definition file. A definition is for one
/// file: the pack's chosen maps and patches must all be on the same file of the
/// project (a pack with none is taken to be for the project's first file),
/// otherwise this refuses and names the files.
pub fn export(manifest: &Manifest, identity: Option<&Value>, pack: &Pack, only: Option<&[String]>) -> Result<String, String> {
    let chosen = selection(pack, only);
    let mut used: Vec<&str> = Vec::new();
    let places = chosen
        .maps
        .iter()
        .map(|m| m.element_id.as_str())
        .chain(chosen.patches.iter().map(|p| p.element_id.as_str()))
        .chain(chosen.symbols.iter().filter(|s| s.kind == crate::symbols::SymbolKind::File).map(|s| s.element_id.as_str()))
        .chain(chosen.fault_tables.iter().map(|t| t.element_id.as_str()));
    for id in places {
        if !used.contains(&id) {
            used.push(id);
        }
    }
    let name_of = |id: &str| {
        manifest
            .elements
            .iter()
            .find(|e| e.element_id == id)
            .map_or_else(|| id.to_string(), |e| if e.name.is_empty() { id.to_string() } else { e.name.clone() })
    };
    let element = match used.as_slice() {
        [] => manifest.elements.first().map(|e| e.element_id.as_str()).ok_or("the project has no file")?,
        [one] => one,
        many => {
            let names: Vec<String> = many.iter().map(|id| format!("\"{}\"", name_of(id))).collect();
            return Err(format!(
                "\"{}\" has maps on {} files ({}). A definition is for one file: move the maps of one file into a pack of their own, then export that.",
                pack.name,
                many.len(),
                names.join(", ")
            ));
        }
    };
    let Some(target) = target_of(manifest, element, identity) else {
        return Err(format!("the maps are on a file this project does not have ({element})"));
    };
    let e = manifest.elements.iter().find(|e| e.element_id == element).expect("target_of found it");
    Ok(write(pack, only, target, Some(memory_of(e))))
}

/// The name of a pack made safe to be a file name (without the ending), on
/// every system: letters, digits, spaces, `-` and `_` only (so no folder, drive,
/// stream or dot), at most 100 characters, not empty, and not a name Windows
/// keeps for a device (`CON`, `NUL`, `COM1`, ...). A pack named `..\..\x`
/// becomes `______x`; one named `CON` becomes `_CON`.
pub fn file_stem(pack_name: &str) -> String {
    let safe: String = pack_name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).take(100).collect();
    let safe = safe.trim();
    let safe = if safe.is_empty() { "definition".to_string() } else { safe.to_string() };
    if crate::project::is_reserved_device_name(&safe) { format!("_{safe}") } else { safe }
}

/// A file name for a pack's definition: its name made safe ([`file_stem`]),
/// with the ending.
pub fn file_name(pack_name: &str) -> String {
    format!("{}.{EXTENSION}", file_stem(pack_name))
}
