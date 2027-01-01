//! Printable, offline evidence for a specific working image.
pub(crate) mod hex_page;
pub(crate) mod map_page;
pub(crate) mod output;
mod pdf;
#[cfg(test)]
pub(crate) mod printing_tests;
use super::super::grid::HexGrid;
use eframe::egui;
use le_core::{
    checksum::Registry,
    index::keys,
    maps::{AxisDir, MapDef},
    preflight,
    project::{
        Project, fsio,
        receipts::{Receipt, checksum_summary},
    },
};
use pdf::{GREY, INK, Pdf, RED, TEAL};
use std::{io::Write, ops::Range, path::Path};

#[derive(Default)]
pub(crate) struct Report {
    pub open: bool,
    selection: bool,
    client: bool,
    message: String,
}

impl Report {
    pub fn show(&mut self, ctx: &egui::Context, p: &Project, g: &HexGrid, registry: &Registry) {
        if !self.open {
            return;
        }
        let mut open = true;
        egui::Window::new("Change report").open(&mut open).resizable(false).show(ctx, |ui| {
            ui.label(format!("{} · {} · marked Original to working image", p.manifest().name, p.active_element().name));
            ui.checkbox(&mut self.selection, "Limit map and byte details to the current hex selection");
            ui.checkbox(&mut self.client, "Include client name and job number");
            ui.weak("Image hashes, coverage and receipt checks always use the whole active memory.");
            ui.weak("Up to 256 changed maps and 4,096 individual byte differences. Counts cover the full scope.");
            let ok = !self.selection || g.has_selection();
            if !ok {
                ui.label("Select bytes in the hex editor first.");
            }
            let mut message = std::mem::take(&mut self.message);
            output::buttons(ui, ok, "change-report", &mut message, || self.render(p, g, registry));
            self.message = message;
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
        });
        self.open = open;
        if !open {
            self.message.clear();
            self.client = false;
            self.selection = false;
        }
    }

    fn render(&self, p: &Project, g: &HexGrid, registry: &Registry) -> Result<Vec<u8>, String> {
        if p.active_index() != g.element_index {
            return Err("Memory changed. Reopen the report.".into());
        }
        let element = p.active_element();
        let original = p.original(g.element_index).ok_or("Missing Original.")?;
        let data = g.image.data();
        if original.len() != data.len() {
            return Err("Image sizes differ.".into());
        }
        let selection = if self.selection {
            if !g.has_selection() {
                return Err("No selection.".into());
            }
            g.selected_ranges().to_vec()
        } else {
            std::iter::once(0..data.len()).collect()
        };
        let differences = Delta { original, data, selection };
        let mut changed = 0;
        let mut sample = vec![];
        for r in &differences.selection {
            for at in r.clone() {
                if original[at] != data[at] {
                    changed += 1;
                    if sample.len() < 4096 {
                        sample.push(at);
                    }
                }
            }
        }
        let versions = p.versions();
        let reference = p.version(&versions.original_version_id).ok_or("Missing Original version.")?;
        let working = p.version(&versions.working_base_version_id).ok_or("Missing working version.")?;
        let hash = fsio::sha256_hex(data);
        let unsaved = working.elements.get(&element.element_id).is_none_or(|e| e.sha256 != hash);
        let mut pdf = Pdf::new(fsio::now_utc());
        pdf.line("Calibration change report", 24, INK);
        pdf.pair("Project", &p.manifest().name);
        pdf.pair("Memory", &format!("{}   /   {}   /   {} bytes", element.name, element.element_id, data.len()));
        if self.client {
            for (key, label) in [(keys::CLIENT_NAME, "Client"), (keys::CLIENT_NUMBER, "Job number")] {
                if let Some(value) = p.manifest().properties.get(key) {
                    pdf.pair(label, value);
                }
            }
        }
        pdf.pair("Marked Original", &reference.name);
        pdf.pair("Original SHA-256", &fsio::sha256_hex(original));
        pdf.pair(if unsaved { "Base + edits" } else { "Working version" }, &working.name);
        pdf.pair("Working SHA-256", &hash);
        pdf.heading("Export evidence");
        let receipts = p.receipts().map_err(|e| format!("Could not read export evidence. {e}"))?;
        let matched = matching_receipt(&receipts, p, &hash);
        if let Some(r) = matched {
            let status = checksum_summary(&r.checksum_methods);
            let status = if status == r.checksums { status } else { "not checked" };
            let (caption, ink) = match status {
                "verified" | "corrected and rechecked" => ("RECORDED CHECKS", TEAL),
                "failed" => ("FAILED", RED),
                _ => ("UNCHECKED", RED),
            };
            pdf.line(&format!("{caption}    /    {status}    /    {}    /    {}", r.format, r.at), 12, ink);
            pdf.pair("Export receipt", &r.receipt_id);
            pdf.pair("File SHA-256", if r.file_sha256.is_empty() { "Unavailable" } else { &r.file_sha256 });
            for method in r.checksum_methods.iter().take(40) {
                pdf.pair(&method.block, &format!("{}   /   {}   /   {}", method.method_id, method.method_version, method.state));
            }
            if r.checksum_methods.len() > 40 {
                pdf.line("Showing the first 40 recorded methods.", 9, GREY);
            }
        } else {
            pdf.line("UNCHECKED    /    No export receipt matches this version, memory and image.", 12, RED);
        }
        pdf.heading("Current checksum coverage   /   whole memory");
        let review = preflight::review_with_registry(p, data, registry)?;
        pdf.line(
            &format!(
                "{} changed bytes    /    {} changed maps    /    {} unmapped bytes",
                review.changed_bytes, review.changed_maps, review.unmapped_bytes
            ),
            11,
            INK,
        );
        match review.coverage {
            Some(c) => {
                pdf.line(
                    &format!("{} covered    /    {} uncovered    /    {} checksum storage", c.covered, c.uncovered, c.storage),
                    11,
                    if c.uncovered != 0 || c.uncertain { RED } else { TEAL },
                );
                if c.uncertain {
                    pdf.line("Provisional coverage. A provider or storage range could not be resolved.", 10, RED);
                }
            }
            None => {
                pdf.line(&format!("No local blocks configured. {} changed bytes have no local coverage.", review.changed_bytes), 11, RED)
            }
        }
        for kind in [preflight::Finding::MirrorDivergence, preflight::Finding::MirrorUnchecked] {
            if let Some(group) = review.findings.get(&kind) {
                pdf.heading(if kind == preflight::Finding::MirrorDivergence {
                    "Mirror pairs that differ"
                } else {
                    "Incomplete mirror checks"
                });
                for (_, detail) in &group.examples {
                    pdf.line(detail, 10, RED);
                }
            }
        }
        if let Some(group) = review.findings.get(&preflight::Finding::OutsideChecksum) {
            let examples =
                group.examples.iter().filter_map(|(at, _)| at.map(|x| format!("{x:08X}"))).take(6).collect::<Vec<_>>().join("   ");
            pdf.pair("Uncovered examples", &examples);
        }
        pdf.heading(if self.selection { "Selected differences" } else { "Whole memory differences" });
        pdf.line(
            &format!(
                "{changed} changed bytes    /    {} selected ranges    /    offsets local to this memory",
                differences.selection.len()
            ),
            11,
            INK,
        );
        let mut maps = 0;
        for (pack, enabled) in p.pack_list() {
            if !enabled {
                continue;
            }
            for map in pack.maps.iter().filter(|m| m.element_id == element.element_id && !m.potential) {
                if differences.plot(&mut pdf, map, &pack.name, maps < 256) {
                    maps += 1;
                }
            }
        }
        if maps == 0 {
            pdf.line("No confirmed map changes in this scope.", 10, GREY);
        }
        if maps > 256 {
            pdf.line(&format!("Showing the first 256 of {maps} changed maps. Narrow the selection for further detail."), 10, RED);
        }
        if changed > 0 {
            pdf.heading("Byte differences   /   hexadecimal");
            if changed > sample.len() {
                pdf.line(&format!("Showing the first {} of {changed} differences.", sample.len()), 10, RED);
            }
            for (row, group) in sample.chunks(4).enumerate() {
                if row == 0 || pdf.y < 75 {
                    pdf.room(35);
                    for i in 0..4 {
                        pdf.text(40 + i * 130, pdf.y, 9, TEAL, "Offset         Original  /  Now", 127);
                    }
                    pdf.y -= 17;
                }
                for (n, &at) in group.iter().enumerate() {
                    let x = 40 + 130 * n as i32;
                    pdf.text(x, pdf.y, 10, INK, &format!("{at:08X}"), 58);
                    pdf.text(x + 61, pdf.y, 10, GREY, &format!("{:02X}", original[at]), 22);
                    pdf.text(x + 92, pdf.y, 10, TEAL, &format!("{:02X}", data[at]), 22);
                }
                pdf.y -= 15;
            }
        }
        Ok(pdf.finish())
    }
}

fn matching_receipt<'a>(receipts: &'a [Receipt], p: &Project, hash: &str) -> Option<&'a Receipt> {
    receipts.iter().rev().find(|r| {
        r.image_sha256 == hash
            && r.length == p.active_element().length
            && r.element_id == p.active_element().element_id
            && r.version_id == p.versions().working_base_version_id
    })
}

struct Delta<'a> {
    original: &'a [u8],
    data: &'a [u8],
    selection: Vec<Range<usize>>,
}
impl Delta<'_> {
    fn selected(&self, at: usize) -> bool {
        self.selection.get(self.selection.partition_point(|r| r.end <= at)).is_some_and(|r| r.contains(&at))
    }
    fn plot(&self, pdf: &mut Pdf, m: &MapDef, pack: &str, draw: bool) -> bool {
        let mut mask = [0xff; 4];
        if let Some(bits) = m.bits {
            m.storage.encode(bits.mask(), &mut mask[..m.width()]);
        }
        let mut points = vec![];
        let mut cells = 0;
        for i in 0..m.cells() {
            let cols = m.columns as usize;
            let at = m.cell_offset(i / cols, i % cols);
            let Some(a) = le_core::decode(self.original, at, m.storage) else { continue };
            let Some(b) = le_core::decode(self.data, at, m.storage) else { continue };
            let (a, b) = (m.field(a), m.field(b));
            if a == b || !(at..at + m.width()).any(|j| self.selected(j) && (self.original[j] ^ self.data[j]) & mask[j - at] != 0) {
                continue;
            }
            cells += 1;
            if points.len() < 128 {
                points.push((a, b));
            }
        }
        let axes = [AxisDir::X, AxisDir::Y]
            .into_iter()
            .filter(|&d| m.axis_ranges(d).iter().any(|r| r.clone().any(|at| self.selected(at) && self.original[at] != self.data[at])))
            .count();
        if cells + axes == 0 {
            return false;
        }
        if draw {
            pdf.room(if cells > 0 { 144 } else { 55 });
            pdf.y -= 6;
            pdf.line(&format!("{}   /   {}   /   {:08X}", m.name, pack, m.address), 12, INK);
            pdf.line(
                &format!("{cells} changed cells    /    {axes} changed axes    /    first {} changed values in row order", points.len()),
                10,
                GREY,
            );
            pdf.chart(&points);
        }
        true
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if !path.extension().is_some_and(|v| v.eq_ignore_ascii_case("pdf")) {
        return Err("Choose a .pdf file.".into());
    }
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| format!("Choose a new file. {e}"))?;
    if let Err(e) = f.write_all(bytes).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(path);
        return Err(e.to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::{
        DataMode,
        maps::{Origin, Pack},
        project::receipts::{ChecksumMethodUse, ExportDone},
    };
    #[test]
    fn report_selection_ignores_unrelated_fields_in_a_shared_word() {
        let mut m = MapDef::new("Low bit", "a", 0, 1, 1, DataMode::U16HiLo);
        m.bits = Some(le_core::maps::BitField { offset: 0, width: 1 });
        let mut pdf = Pdf::new(String::new());
        let mut delta = Delta { original: &[0, 0], data: &[0xAA, 1], selection: std::iter::once(0..1).collect() };
        assert!(!delta.plot(&mut pdf, &m, "pack", true));
        delta.selection = std::iter::once(1..2).collect();
        assert!(delta.plot(&mut pdf, &m, "pack", true));
    }

    #[test]
    fn pdf_matches_memory_version_and_exact_image_and_never_replaces_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = crate::maps_ui::two_elements(&dir.path().join("report.ltproj"), &[0; 1024]);
        p.set_name("Synthetic example · two memories").unwrap();
        p.set_property(keys::CLIENT_NAME, "Example client").unwrap();
        let mut pack = Pack::new("Workshop", Origin::User);
        for i in 0..6 {
            pack.maps.push(MapDef::new(&format!("Reference curve {}", i + 1), &p.active_element().element_id, 64 * i, 16, 1, DataMode::U8));
        }
        p.save_pack(pack).unwrap();
        let bytes = (0..1024).map(|i| ((i % 16) * (i % 16) + 1) as u8).collect::<Vec<_>>();
        p.write(0, 0, &bytes).unwrap();
        let mut g = crate::app::session::project_grid(&p, 1.);
        let file = dir.path().join("example.bin");
        std::fs::write(&file, &bytes).unwrap();
        let methods = [ChecksumMethodUse {
            block: "Test only".into(),
            method_id: "Simulated".into(),
            method_version: "1".into(),
            state: "OK".into(),
            provider: None,
        }];
        let done = |element| ExportDone {
            file: &file,
            format: "Binary",
            base_address: 0,
            element,
            image: &bytes,
            confirmed: false,
            user: "",
            checksum_methods: &methods,
        };
        let mut receipt = p.record_export(done(1)).unwrap();
        let hash = fsio::sha256_hex(&bytes);
        assert!(matching_receipt(&[receipt.clone()], &p, &hash).is_none());
        receipt.element_id = p.active_element().element_id.clone();
        receipt.version_id = "another".into();
        assert!(matching_receipt(&[receipt], &p, &hash).is_none());
        let registry = Registry::default();
        let report = Report::default();
        let pdf = report.render(&p, &g, &registry).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.7") && pdf.ends_with(b"%%EOF\n"));
        let path = dir.path().join("out.pdf");
        write_new(&path, &pdf).unwrap();
        assert!(write_new(&path, b"replacement").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), pdf);
        p.record_export(done(0)).unwrap();
        let receipts = p.receipts().unwrap();
        assert!(matching_receipt(&receipts, &p, &hash).is_some());
        assert!(matching_receipt(&receipts, &p, &fsio::sha256_hex(&[9; 1024])).is_none());
        let selected = Report { selection: true, client: true, ..Default::default() };
        assert!(selected.render(&p, &g, &registry).is_err());
        g.select_ranges(vec![0..16, 128..144]);
        let short = selected.render(&p, &g, &registry).unwrap();
        assert!(pdf.len() > short.len());
        if let Some(folder) = std::env::var_os("LE_TEST_REPORT_DIR") {
            write_new(&Path::new(&folder).join("full.pdf"), &pdf).unwrap();
            write_new(&Path::new(&folder).join("selection.pdf"), &short).unwrap();
        }
    }
}
