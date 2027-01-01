//! Reading and writing ECU files in the formats `le_core::formats` knows:
//! raw binary, Intel HEX and Motorola S-record. Every export is
//! confirmed first, read back, checked and recorded in
//! the project's receipts (SPEC3 CHK-5).

use crate::checksum_ui::ExportChecks;
use le_core::project::{
    Project, fsio,
    receipts::{ChecksumMethodUse, checksum_summary},
};
use std::path::Path;

use le_core::formats::{self, FileFormat, Layout};
use le_core::preflight::{self, Finding, Review};

/// Extensions offered in open dialogs.
pub const EXTENSIONS: [&str; 14] = ["bin", "ori", "mod", "rom", "img", "hex", "ihex", "s19", "s28", "s37", "srec", "mot", "hexdump", "ols"];

/// The decoded bytes and the record layout used for the next export.
#[cfg(test)]
pub fn read_image(path: &Path, expected: usize) -> Result<formats::FileImage, String> {
    let image = le_core::project::Project::read_image_file(path).map_err(|e| e.to_string())?;
    if expected > 0 && image.bytes.len() != expected {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let how = match image.layout.format() {
            FileFormat::Binary => String::new(),
            f => format!(" (read as {}, from {:X})", f.label(), image.layout.base_address),
        };
        return Err(format!("{name} holds {} bytes{how}; this project's file is {expected}", image.bytes.len()));
    }
    Ok(image)
}

#[derive(Clone, Copy)]
pub struct ExportOptions {
    pub format: FileFormat,
    pub base: u32,
    pub include_gaps: bool,
}

impl ExportOptions {
    fn write(self, path: &Path, bytes: &[u8], source: Option<&Layout>) -> Result<(Layout, usize), String> {
        let layout = match source {
            Some(l) => l.for_export(bytes, self.format, self.base, self.include_gaps).map_err(|e| e.to_string())?,
            None => Layout::new(self.format, self.base, bytes.len() as u32),
        };
        let out = formats::write(bytes, &layout).map_err(|e| e.to_string())?;
        le_core::project::fsio::atomic_write(path, &out).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        Ok((layout, out.len()))
    }
}

/// The warning when no current check is available (SPEC3 CHK-5).
pub const CHECKSUM_WARNING: &str = "Checksums are not calculated. An ECU may reject a file with incorrect checksums or fail to start. Verify the checksums before writing this file to an ECU.";

/// The tick box the user must set before Export is offered.
pub const CHECKSUM_ACCEPT: &str = "I understand that checksums are not checked, and I take responsibility";

struct ExportSource {
    document: crate::app::document::DocumentStamp,
    hash: String,
    packs: u64,
    writable: bool,
    review: Result<Review, String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ExportAction {
    Write(u32),
    PreviewLocal,
    Inspect(usize),
    Cancel,
}

/// An export waiting for the user's confirmation and, for HEX or S-record,
/// the ECU address of the first byte.
pub struct ExportAsk {
    source: Option<ExportSource>,
    pub split: Option<crate::project::chips::Split>,
    pub path: std::path::PathBuf,
    pub format: FileFormat,
    pub base: String,
    entry: Option<u32>,
    /// Number of occupied runs and the first few offsets for the preview.
    ranges: usize,
    preview: Vec<(u32, u32)>,
    changed_gap: bool,
    include_gaps: bool,
    /// The checksum confirmation is ticked.
    pub accepted: bool,
    /// What the Checksums window found for the blocks the user defined, for
    /// this file as it is now; `None` when there are none or they were not
    /// checked since the last change. Shown above the warning, which stays:
    /// no algorithm is qualified for an ECU yet.
    pub checksums: Option<String>,
    /// The blocks that could not be checked, each with its own reason (their
    /// provider is missing, not granted, changed, incompatible or not ready,
    /// or its routine failed). Named here so they are never lost in a count.
    pub cannot_check: Vec<String>,
    /// Local checks are captured again before writing in case settings have changed.
    pub(crate) local: Option<ExportChecks>,
    pub(crate) local_only: bool,
    pub(crate) online_only: bool,
    pub(crate) local_preview: Option<Result<Vec<u8>, String>>,
    pub(crate) local_review: Option<Review>,
    pub(crate) local_job: Option<crate::app::background::Background<Result<Vec<u8>, String>>>,
    /// The online checksum check, when an account extension is there.
    pub online: Option<crate::services::online::ExportCheck>,
    /// The session is open: the online check can be asked for.
    pub signed_in: bool,
    /// The user chose Fix and export.
    pub fix: bool,
}

impl ExportAsk {
    pub fn new(path: std::path::PathBuf, format: FileFormat) -> Self {
        Self {
            source: None,
            split: None,
            path,
            format,
            base: String::new(),
            entry: (format == FileFormat::SRecord).then_some(0),
            ranges: 0,
            preview: Vec::new(),
            changed_gap: false,
            include_gaps: false,
            accepted: false,
            checksums: None,
            cannot_check: Vec::new(),
            local: None,
            local_only: false,
            online_only: false,
            local_job: None,
            local_preview: None,
            local_review: None,
            online: None,
            signed_in: false,
            fix: false,
        }
    }

    #[cfg(test)]
    pub fn for_document(
        path: std::path::PathBuf,
        format: FileFormat,
        grid: &crate::grid::HexGrid,
        project: &le_core::project::Project,
    ) -> Self {
        Self::for_checked_document(path, format, grid, project, None)
    }

    pub(crate) fn for_checked_document(
        path: std::path::PathBuf,
        format: FileFormat,
        grid: &crate::grid::HexGrid,
        project: &le_core::project::Project,
        local: Option<ExportChecks>,
    ) -> Self {
        let mut ask = Self::new(path, format);
        ask.local = local;
        if format == FileFormat::Binary {
            ask.split = crate::project::chips::Split::new(project, &ask.path, grid.image.len());
        } else if let Some(layout) = project.working_layout(project.active_index()) {
            ask.base = format!("{:X}", layout.base_address);
            ask.entry = layout.entry_point();
            ask.ranges = layout.blocks.len();
            ask.preview = layout.blocks.iter().take(3).map(|b| (b.start - layout.base_address, b.len)).collect();
            ask.changed_gap = layout.changed_gap(grid.image.data()).unwrap_or(true);
        }
        ask.source = Some(ExportSource {
            document: crate::app::document::DocumentStamp::capture(grid, Some(project)),
            hash: le_core::project::fsio::sha256_hex(grid.image.data()),
            packs: project.pack_generation(),
            writable: project.is_writable(),
            review: match &ask.local {
                Some(checks) => checks.review(project, grid.image.data()),
                None => preflight::review(project, grid.image.data()),
            },
        });
        ask
    }

    pub(crate) fn preview_local(&mut self, ctx: &eframe::egui::Context, bytes: &[u8], checks: ExportChecks) {
        let image = bytes.to_vec();
        self.local_job = Some(crate::app::background::Background::spawn(ctx, "lt-export-preview", move || checks.corrected(&image)));
    }

    pub(crate) fn poll_local(&mut self, project: &Project) {
        let Some(job) = &self.local_job else { return };
        let Some(result) = job.answer("Checksum review stopped.") else { return };
        self.local_job = None;
        self.local_preview = Some(result.and_then(|bytes| {
            self.local_review = Some(match &self.local {
                Some(checks) => checks.review(project, &bytes)?,
                None => preflight::review(project, &bytes)?,
            });
            Ok(bytes)
        }));
        self.accepted = false;
    }

    pub fn options(&self, base: u32) -> ExportOptions {
        ExportOptions { format: self.format, base, include_gaps: self.include_gaps }
    }

    pub fn matches(&self, grid: &crate::grid::HexGrid, project: &le_core::project::Project) -> bool {
        self.source.as_ref().is_some_and(|source| {
            source.document.matches(grid, Some(project))
                && source.packs == project.pack_generation()
                && source.hash == le_core::project::fsio::sha256_hex(grid.image.data())
        })
    }
}

mod export_ui;
pub(crate) use export_ui::finding_label;
pub(crate) use export_ui::show_review;

/// Verify the same bytes as the emitted image, even when the working file
/// stays unmodified. Online results are bound to this output by its digest.
#[derive(Default)]
pub(crate) struct Readback<'a> {
    pub checks: Option<&'a ExportChecks>,
    pub before: Option<&'a [u8]>,
    pub online: &'a [ChecksumMethodUse],
    pub unavailable: Option<&'a str>,
}

impl Readback<'_> {
    pub fn verify(&self, emitted: &[u8]) -> Vec<ChecksumMethodUse> {
        let mut methods = self.checks.map(|c| c.verify(emitted, self.before)).unwrap_or_default();
        if let Some(why) = self.unavailable {
            methods.push(ChecksumMethodUse {
                block: "Local checks".into(),
                method_id: "configuration".into(),
                method_version: String::new(),
                provider: None,
                state: format!("cannot be checked: {why}"),
            });
        }
        methods.extend_from_slice(self.online);
        methods
    }
}

fn readback(path: &Path, expected: &[u8], layout: &Layout, encoded_len: usize) -> Result<(Vec<u8>, Vec<u8>), String> {
    let encoded = fsio::read_bounded(path, encoded_len as u64).map_err(|e| e.to_string())?;
    if encoded.len() != encoded_len {
        return Err("Encoded file size has changed.".into());
    }
    let opts = formats::ReadOptions { max_len: expected.len(), fill: layout.fill };
    let decoded = formats::read_as(layout.format(), &encoded, &opts).map_err(|e| e.to_string())?;
    if decoded.bytes != expected {
        return Err("Decoded output differs from the reviewed image.".into());
    }
    if layout.format() != FileFormat::Binary
        && (decoded.layout.base_address != layout.base_address
            || decoded.layout.entry_point() != layout.entry_point()
            || decoded.layout.blocks != layout.blocks)
    {
        return Err("Decoded output address layout differs from the reviewed layout.".into());
    }
    Ok((decoded.bytes, encoded))
}

/// The low-level test entry point has no active plugin registry.
#[cfg(test)]
pub fn export_and_record(
    project: Option<&mut Project>,
    path: &Path,
    bytes: &[u8],
    options: ExportOptions,
    user: &str,
    methods: &[ChecksumMethodUse],
) -> String {
    write_checked(project, path, bytes, options, user, Readback { online: methods, ..Default::default() })
}

pub(crate) fn write_checked(
    project: Option<&mut Project>,
    path: &Path,
    bytes: &[u8],
    options: ExportOptions,
    user: &str,
    checks: Readback<'_>,
) -> String {
    let ExportOptions { format, base, .. } = options;
    let source = project.as_ref().and_then(|p| p.working_layout(p.active_index()));
    let (layout, len) = match options.write(path, bytes, source) {
        Ok(written) => written,
        Err(e) => return format!("not exported: {e}"),
    };
    let (emitted, encoded) = match readback(path, bytes, &layout, len) {
        Ok(emitted) => emitted,
        Err(e) => return format!("Export verification failed for {}. {e} No verified receipt was issued.", path.display()),
    };
    let methods = checks.verify(&emitted);
    let status = checksum_summary(&methods);
    let done = format!("exported {} as {}; checksums {status}", path.display(), format.label());
    let Some(project) = project else { return done };
    let record = le_core::project::receipts::ExportDone {
        file: path,
        format: format.label(),
        base_address: u64::from(base),
        element: project.active_index(),
        image: &emitted,
        confirmed: true,
        user,
        checksum_methods: &methods,
    };
    match project.record_readbacks([(record, &encoded)]) {
        Ok(_) => done,
        Err(e) => format!("{done}; the export was not recorded: {e}"),
    }
}

#[cfg(test)]
mod tests;
