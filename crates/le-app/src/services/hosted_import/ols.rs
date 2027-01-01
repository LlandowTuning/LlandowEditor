//! Map-only WinOLS intake. Ask the existing project provider for its verified
//! native project, but never install its images or versions over an open project.
use super::*;
use le_core::project::attachments::CONVERTED_FILE;
use le_services::project_import::{Format as FileFormat, Input, NativeSelection, Request, native};

pub(super) const NEED_PROVIDER: &str = "Choose an extension that imports WinOLS projects.";

pub(super) fn convert(source: &Source, service: Services, stop: &Arc<AtomicBool>) -> Result<Output, String> {
    if !service.supports_native_project(FileFormat::Ols) {
        return Err(NEED_PROVIDER.into());
    }
    let check = || if stop.load(Ordering::Acquire) { Err("Import cancelled.".to_owned()) } else { Ok(()) };
    check()?;
    let request = Request {
        element: source.id.clone(),
        inputs: vec![Input { format: FileFormat::Ols, bytes: source.bytes.clone() }],
        order: None,
        retain_inputs: true,
        responsibility_accepted: true,
    };
    request.check()?;
    let proposal = service.import_project_file(&request, stop.clone())?;
    check()?;
    proposal.check(&request)?;
    if proposal.images.first().is_none_or(|image| image.sha256 != source.digest) {
        return Err("The first WinOLS image does not match the selected Original. No maps changed.".into());
    }
    if proposal.definition.is_none() {
        return Err("The project converter returned no saved map definitions. No maps changed.".into());
    }
    let name = source.file();
    let selected = NativeSelection { request: &request, proposal: &proposal, original: 0, children: &[], include_maps: true, name: &name };
    let package = service.native_project(&selected)?;
    check()?;
    let delivered = native::validate(package, &selected)?;
    check()?;
    Ok(Output::Project { bytes: proposal.definition.unwrap(), provider: delivered.conversion().provider.clone(), notes: proposal.notes })
}

impl Source {
    pub(super) fn is_ols(&self) -> bool {
        self.account() && crate::project::drop_in::is_ols(&self.path)
    }

    /// Project imports have no path-based map owner. Bind the original pack
    /// on its first refresh only when the exact converted input is still held.
    /// A matching name or a provider-supplied pack ID is insufficient.
    pub(crate) fn project_source(&self, p: &Project, incoming: &Pack) -> Result<(Option<String>, bool), String> {
        if !self.is_ols() {
            return Ok((None, false));
        }
        let info = incoming.source.as_ref().ok_or("Missing WinOLS source information.")?;
        let provider = info.converter.as_ref().ok_or("Missing project converter.")?;
        let files = p.attachments().map_err(|e| e.to_string())?;
        let mut inputs = files.iter().filter(|a| {
            a.kind == CONVERTED_FILE
                && a.version_id.as_ref() == Some(&self.original)
                && a.source == self.file()
                && a.conversion.as_ref().is_some_and(|c| c.provider == *provider)
        });
        let mut candidates = p.pack_list().map(|(pack, _)| pack).filter(|pack| {
            pack.owner.is_none()
                && pack.origin == Origin::Imported
                && pack
                    .source
                    .as_ref()
                    .is_some_and(|s| s.format == info.format && s.file_name == info.file_name && s.converter.as_ref() == Some(provider))
                && !(pack.maps.is_empty() && pack.dismissed.is_empty())
                && pack.maps.iter().chain(pack.dismissed.iter().map(|d| &d.map)).all(|map| map.element_id == self.id)
        });
        let target = candidates.next();
        let invalid = "This WinOLS file cannot be matched to a unique original import. No maps changed.";
        if candidates.next().is_some() {
            return Err(invalid.into());
        }
        let Some(input) = inputs.next() else {
            return if target.is_none() { Ok((None, false)) } else { Err(invalid.into()) };
        };
        if inputs.next().is_some() {
            return Err(invalid.into());
        }
        if input.length != self.bytes.len() as u64 || input.sha256 != fsio::sha256_hex(&self.bytes) {
            return if target.is_none() { Ok((None, false)) } else { Err(invalid.into()) };
        }
        let path = p.attachment_path(input).map_err(|e| e.to_string())?;
        let retained = fsio::fingerprint_confined(p.root(), &path, input.length).map_err(|e| e.to_string())?;
        if retained.len != input.length || retained.sha256 != input.sha256 {
            return Err(invalid.into());
        }
        Ok((target.map(|pack| pack.pack_id.clone()), true))
    }
}
