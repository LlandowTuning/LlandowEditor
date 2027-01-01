//! Dry runs use the same host, proposal checks and service adapters as
//! the editor, with no persisted grants, settings, account or identity.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use le_core::checksum::{Algorithm, Block, Input, Order, Storage};
use le_core::project::fsio;
use le_core::{Image, limits};
use le_ext::{Capability, Environment, Grants, Host, Loaded, RunInput, proposals, services};
use le_services::{ConvertTarget, IdentifyInput, ServiceRegistry};

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fsio::read_bounded(path, limits::MAX_ELEMENT_BYTES as u64).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn test(host: &Arc<Host>, loaded: &Loaded, entry: &str, path: &Path, args: &[String]) -> Result<(), String> {
    let m = &loaded.manifest;
    let caps = m.requested();
    if let Some(cap) = [Capability::Net, Capability::InstallSerial, Capability::MachineId].into_iter().find(|cap| caps.contains(cap)) {
        return Err(format!(
            "This plugin needs \"{cap}\". Offline fixtures cannot grant it. Use check to validate the plugin without running it."
        ));
    }
    let env = Arc::new(Environment::in_memory());
    let mut grants = Grants::default();
    grants.grant(m, &loaded.hash, &caps);
    let bytes = read(path)?;
    let len = bytes.len();
    if let Some(command) = m.command(entry) {
        let mut params: BTreeMap<_, _> = command.params.iter().map(|p| (p.id.clone(), p.default.clone())).collect();
        for arg in args {
            let (key, value) = arg.split_once('=').ok_or("Expected parameter=value")?;
            *params.get_mut(key).ok_or_else(|| format!("Unknown parameter {key}"))? = value.to_string();
        }
        let image = Arc::new(Image::new(bytes));
        let input = RunInput {
            command: command.id.clone(),
            params,
            image: image.clone(),
            ranges: vec![0..len],
            selection: false,
            cursor: 0,
            maps: Vec::new(),
            selected_map: None,
            ecu: Default::default(),
            env: env.env_for(m, &caps)?,
        };
        let out = host.run(loaded, &grants, input, Arc::new(AtomicBool::new(false))).map_err(|e| e.to_string())?;
        for line in &out.log {
            println!("{}", line.escape_debug());
        }
        let edits = proposals::edit_proposal(&out, &image, &[], &command.title)?;
        let (maps, issues) = proposals::definitions(&out, "fixture", len);
        if !issues.is_empty() {
            return Err(issues.join(", "));
        }
        println!("{} proposed edits, {} maps, {} fuel. No changes applied.", edits.patches.len(), maps.len(), out.fuel_used);
        return Ok(());
    }

    let service = m.service(entry).ok_or_else(|| format!("Unknown command or service {entry}"))?;
    let id = services::provider_id(&m.id, &service.id);
    let mut registry = ServiceRegistry::new();
    for missing in services::provide_plugin(host, loaded, &grants, &env, &mut registry) {
        if missing.provider.id == id {
            return Err(missing.reason);
        }
    }
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("fixture.bin");
    if let Some((_, routine)) = registry.map_converters().iter().find(|(p, _)| p.id == id) {
        let [target] = args else { return Err("Supply the target binary after the map fixture.".into()) };
        let image = read(Path::new(target))?;
        let target = ConvertTarget { image: &image, sha256: &fsio::sha256_hex(&image) };
        let result = routine.convert(name, &bytes, &target)?;
        le_core::ltdef::parse_converted(result.as_bytes())?;
        println!("Converted to {} bytes of .ltdef", result.len());
    } else if !args.is_empty() {
        return Err("This service takes a single fixture.".into());
    } else if let Some((_, routine)) = registry.file_converters().iter().find(|(p, _)| p.id == id) {
        let result = routine.convert(name, &bytes)?;
        result.check()?;
        for item in result.elements {
            println!("{:?}  {} bytes", item.name, item.bytes.len());
        }
    } else if let Some((_, routine)) = registry.identifiers().iter().find(|(p, _)| p.id == id) {
        let result = routine.identify(&IdentifyInput { file_name: Some(name), bytes: &bytes })?;
        println!("{result:?}");
    } else if let Some((_, routine)) = registry.checksums().iter().find(|(p, _)| p.id == id) {
        let offset = len.checked_sub(routine.info().storage_bytes).ok_or("Fixture too short for checksum storage.")?;
        let block = Block::new(
            "Fixture",
            Algorithm::Routine { id, params: serde_json::Value::Null },
            vec![0..offset],
            Storage { offset: offset as u64, order: Order::Big, with_complement: false },
        );
        let result = routine.compute(&Input { block: &block, image: &bytes, original: None })?;
        println!("Computed {} for bytes 0..{offset}", services::to_hex(&result));
    } else {
        return Err(format!("Unavailable service {id}"));
    }
    Ok(())
}
