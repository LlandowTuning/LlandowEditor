//! Bridge the public single-file converter contract to the project review.
//! Only the selected image files are inputs. Parent versions never leave the editor.
use super::*;
use le_core::limits::{MAX_ELEMENT_BYTES, MAX_ELEMENTS, MAX_NAME_BYTES, MAX_TEXT_BYTES};
use le_services::{ConvertTarget, FileConverter, MapConverter, ProviderInfo, ProviderSource};

/// The editor's own reader for raw images, Intel HEX and S-record. It needs no
/// plugin, extension or account and keeps the sparse layout of HEX and S-record.
const BUILT_IN_IMAGES: &str = "built-in/images";

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Registered {
    pub file: ProviderInfo,
    pub maps: Option<ProviderInfo>,
}

impl Registered {
    pub fn built_in() -> Self {
        let file = ProviderInfo {
            id: BUILT_IN_IMAGES.into(),
            name: "Image reader".into(),
            version: crate::BUILD.into(),
            source: ProviderSource::BuiltIn,
            contract: 1,
        };
        Self { file, maps: None }
    }

    pub fn is_built_in(&self) -> bool {
        self.file.source == ProviderSource::BuiltIn && self.file.id == BUILT_IN_IMAGES
    }

    pub fn label(&self) -> String {
        let mut label = self.file.record().label();
        if let Some(maps) = &self.maps {
            label.push_str(&format!(" + {}", maps.record().label()));
        }
        label
    }

    pub fn available(&self, registry: &ServiceRegistry) -> bool {
        if self.is_built_in() {
            return self.maps.is_none();
        }
        lookup(registry, registry.file_converters(), &self.file).is_some()
            && self.maps.as_ref().is_none_or(|info| lookup(registry, registry.map_converters(), info).is_some())
    }
}

fn lookup<T: ?Sized>(registry: &ServiceRegistry, list: &[(ProviderInfo, Arc<T>)], info: &ProviderInfo) -> Option<Arc<T>> {
    if !registry.state_of(&info.id).is_ready() {
        return None;
    }
    list.iter().find(|(key, _)| key == info).map(|(_, service)| service.clone())
}

pub(super) fn basename(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// One converter must recognise every image in a group. A companion CSV
/// has a separate map service and is only passed to that service.
pub(super) fn discover(registry: &ServiceRegistry, request: &Request, names: &[String], stop: &AtomicBool) -> Vec<Registered> {
    let mut common: Option<Vec<ProviderInfo>> = None;
    let mut maps = None;
    for (file, name) in request.inputs.iter().zip(names) {
        if stop.load(Ordering::Acquire) || matches!(file.format, Format::Ols | Format::Parent | Format::Ltdef) {
            return vec![];
        }
        let head = &file.bytes[..file.bytes.len().min(4096)];
        if file.format == Format::Csv {
            maps = Some(registry.ready_map_converters_for(name, head).ready);
            continue;
        }
        let ready = registry.ready_file_converters_for(name, head).ready;
        if let Some(common) = &mut common {
            common.retain(|i| ready.iter().any(|(info, _)| info == i));
        } else {
            common = Some(ready.into_iter().map(|(info, _)| info).collect());
        }
    }
    let mut out = Vec::new();
    for file in common.unwrap_or_default() {
        if let Some(maps) = &maps {
            for (info, _) in maps {
                out.push(Registered { file: file.clone(), maps: Some(info.clone()) });
            }
        } else {
            out.push(Registered { file, maps: None });
        }
    }
    out
}

pub(super) struct Converter {
    /// None for the built-in image reader.
    file: Option<Arc<dyn FileConverter>>,
    maps: Option<Arc<dyn MapConverter>>,
}

impl Converter {
    pub fn get(route: &Registered, registry: &ServiceRegistry) -> Result<Self, String> {
        if route.is_built_in() {
            return if route.maps.is_none() { Ok(Self { file: None, maps: None }) } else { Err(NEED_SERVICE.into()) };
        }
        let file = lookup(registry, registry.file_converters(), &route.file).ok_or(NEED_SERVICE)?;
        let maps = route.maps.as_ref().map(|info| lookup(registry, registry.map_converters(), info).ok_or(NEED_SERVICE)).transpose()?;
        Ok(Self { file: Some(file), maps })
    }

    pub fn convert(self, request: &Request, names: &[String], stop: &AtomicBool) -> Result<Converted, String> {
        let mut proposal = Proposal { element: request.element.clone(), ..Default::default() };
        let mut titles = Vec::new();
        let mut total = 0usize;
        for (index, (input, name)) in request.inputs.iter().zip(names).enumerate() {
            if stop.load(Ordering::Acquire) {
                return Err("Conversion cancelled.".into());
            }
            match input.format {
                // The parent version only aligns an online version import. It never leaves the editor.
                Format::Parent => continue,
                Format::Ols | Format::Ltdef => return Err("Unexpected image input.".into()),
                Format::Csv => {
                    let image = proposal.images.first().ok_or("No Original for this map list.")?;
                    let target = ConvertTarget { image: &image.bytes, sha256: &image.sha256 };
                    let text = self.maps.as_ref().ok_or(NEED_SERVICE)?.convert(name, &input.bytes, &target)?;
                    if text.is_empty() || text.len() as u64 > le_core::limits::MAX_DEFINITION_BYTES {
                        return Err("The converter supplied an empty or oversized definition.".into());
                    }
                    proposal.definition = Some(text.into_bytes());
                    continue;
                }
                _ => {}
            }
            let Some(file) = &self.file else {
                proposal.images.push(read_locally(index, input, name)?);
                titles.push(name.clone());
                continue;
            };
            let result = file.convert(name, &input.bytes)?;
            result.check()?;
            if proposal.images.len() + result.elements.len() > MAX_ELEMENTS
                || result.notes.len() > 100
                || result.notes.iter().any(|n| n.len() > MAX_TEXT_BYTES)
                || request.order.is_some() && result.elements.len() != 1
            {
                return Err("The converter returned too many images or invalid notes.".into());
            }
            proposal.notes.extend(result.notes);
            if matches!(input.format, Format::Hex | Format::Srec) {
                proposal
                    .notes
                    .push(format!("{name} was converted to a flat binary. The plugin does not supply the original sparse record layout."));
            }
            for part in result.elements {
                if part.bytes.is_empty()
                    || part.name.trim().is_empty()
                    || part.name.len() > MAX_NAME_BYTES
                    || part.name.chars().any(char::is_control)
                {
                    return Err("The converter supplied an empty image or invalid image name.".into());
                }
                total += part.bytes.len();
                if total > 256 << 20 {
                    return Err("Converted images exceed 256 MiB.".into());
                }
                let mut label = part.name;
                if let Some(base) = part.base_address {
                    base.checked_add(part.bytes.len() as u64 - 1).ok_or("The converted image address overflows.")?;
                    proposal.notes.push(format!("{name} · {label} · base address 0x{base:X}"));
                    label.push_str(&format!(" at 0x{base:X}"));
                }
                titles.push(label);
                proposal.images.push(image(index, part.bytes));
            }
        }
        if let Some(order) = request.order {
            let [low, high] = proposal.images.as_slice() else { return Err("Expected one image for each chip.".into()) };
            let pair = le_core::formats::chips::ChipLayout { order, low_len: low.bytes.len(), high_len: high.bytes.len() };
            let joined = pair.combine(&low.bytes, &high.bytes, MAX_ELEMENT_BYTES)?;
            let (check_low, check_high) = pair.split(&joined)?;
            if check_low != low.bytes || check_high != high.bytes {
                return Err("The chip order is inconsistent.".into());
            }
            proposal.images = vec![image(0, joined)];
            titles = vec![order.label().into()];
            return Ok(Converted { proposal, titles, chips: Some(pair) });
        }
        if proposal.images.is_empty() {
            return Err("The converter returned no usable images.".into());
        }
        Ok(Converted { proposal, titles, chips: None })
    }
}

/// Read one input with the editor's own format readers. A raw image is taken
/// as it is; HEX and S-record keep their blocks and base address.
fn read_locally(index: usize, input: &Input, name: &str) -> Result<Image, String> {
    use le_core::formats::{FileFormat, ReadOptions, read_as};
    let format = match input.format {
        Format::Hex => FileFormat::IntelHex,
        Format::Srec => FileFormat::SRecord,
        Format::Bin | Format::Low | Format::High => FileFormat::Binary,
        _ => return Err(NEED_SERVICE.into()),
    };
    let read = read_as(format, &input.bytes, &ReadOptions { max_len: MAX_ELEMENT_BYTES, ..Default::default() })
        .map_err(|e| format!("{name} — {e}"))?;
    if read.bytes.is_empty() {
        return Err(format!("{name} holds no data."));
    }
    let mut out = image(index, read.bytes);
    if format != FileFormat::Binary {
        out.layout = Some(read.layout);
    }
    Ok(out)
}

fn image(index: usize, bytes: Vec<u8>) -> Image {
    Image { index, offset: None, sha256: fsio::sha256_hex(&bytes), bytes, layout: None, placements: vec![] }
}
