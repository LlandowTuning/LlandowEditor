//! A read-only address book of every memory and an explicit mirror review.
//! Offsets are always local to the stable element ID, including on disk.
use super::document::DocumentStamp;
use crate::{
    compare::protection::{self, Location},
    grid::HexGrid,
};
use eframe::egui;
use le_core::{
    checksum::Registry,
    edit::{Patch, Proposal},
    project::{Backing, Project},
};
use std::ops::Range;
use std::time::{Duration, Instant, SystemTime};

use le_core::preflight::{
    Finding,
    mirrors::{self, End, Rule, Rules},
};

/// "1 difference", "2 differences".
fn counted(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn bytes<'a>(p: &'a Project, g: &'a HexGrid, index: usize) -> Option<&'a [u8]> {
    if index == g.element_index { Some(g.image.data()) } else { p.working(index) }
}

#[derive(Debug, PartialEq)]
struct Review {
    rule: Rule,
    stamp: DocumentStamp,
    source: Vec<u8>,
    before: Vec<u8>,
    target: usize,
    count: usize,
}
trait Examine {
    fn review(&self, p: &Project, g: &HexGrid, registry: &Registry) -> Result<Review, String>;
}
impl Examine for Rule {
    fn review(&self, p: &Project, g: &HexGrid, registry: &Registry) -> Result<Review, String> {
        if g.element_index != p.active_index() {
            return Err("Memory changed. Review again.".into());
        }
        let [(a, ra), (b, rb)] = self.ranges(p)?;
        let slice = |i, r: Range<usize>| -> Result<Vec<u8>, String> {
            if protection::hit(&Location::new(p, i).read(registry)?, r.clone()) {
                return Err("Range overlaps configured checksum storage.".into());
            }
            Ok(bytes(p, g, i).and_then(|v| v.get(r)).ok_or("Range changed.")?.to_vec())
        };
        let source = slice(a, ra)?;
        let before = slice(b, rb)?;
        let count = source.iter().zip(&before).filter(|(a, b)| a != b).count();
        Ok(Review { rule: self.clone(), stamp: DocumentStamp::capture(g, Some(p)), source, before, target: b, count })
    }
}
impl Review {
    fn apply(self, p: &Project, g: &mut HexGrid, registry: &Registry) -> Result<(), String> {
        if !p.is_writable() || self.target != g.element_index || self.count == 0 {
            return Err("Choose the writable destination memory first.".into());
        }
        if self.rule.review(p, g, registry)? != self {
            return Err("A memory or version changed. Review again.".into());
        }
        let label = format!("Mirror {} · {}", self.rule.name, counted(self.count, "byte"));
        let patch = Patch { offset: self.rule.to.offset, before: self.before, after: self.source };
        g.changes.seal();
        let rev = g.image.revision();
        g.commit(Proposal { label: label.clone(), patches: vec![patch], cells: self.count, clamped: 0, merge_key: None });
        g.changes.seal();
        if rev == g.image.revision() {
            return Err(g.note.clone().unwrap_or_else(|| "No differences applied.".into()));
        }
        g.note = Some(label);
        Ok(())
    }
}

#[derive(Default)]
struct Form {
    name: String,
    from: usize,
    to: usize,
    src: String,
    dst: String,
    len: String,
}
impl Form {
    fn for_rule(p: &Project, rule: &Rule) -> Result<Self, String> {
        Ok(Self {
            name: rule.name.clone(),
            from: rule.from.resolve(p, rule.length)?.0,
            to: rule.to.resolve(p, rule.length)?.0,
            src: format!("{:X}", rule.from.offset),
            dst: format!("{:X}", rule.to.offset),
            len: format!("{:X}", rule.length),
        })
    }

    fn value(&self, p: &Project) -> Result<Rule, String> {
        let num = |t: &str| usize::from_str_radix(t.trim().trim_start_matches("0x"), 16).map_err(|_| "Enter offsets and length in hex.");
        let end = |i: usize, t: &str| -> Result<End, String> {
            Ok(End { element: p.manifest().elements.get(i).ok_or("Select a memory.")?.element_id.clone(), offset: num(t)? })
        };
        let name = self.name.trim().to_owned();
        if name.is_empty() || name.len() > 128 {
            return Err("Enter a name up to 128 bytes long.".into());
        }
        Ok(Rule { name, from: end(self.from, &self.src)?, to: end(self.to, &self.dst)?, length: num(&self.len)? })
    }
    fn edit(&mut self, ui: &mut egui::Ui, p: &Project) {
        let items = &p.manifest().elements;
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut self.name);
            ui.label("Length (hex)");
            ui.add(egui::TextEdit::singleline(&mut self.len).desired_width(85.));
        });
        for (caption, index, offset) in [("From", &mut self.from, &mut self.src), ("To", &mut self.to, &mut self.dst)] {
            ui.push_id(caption, |ui| {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_label(caption).selected_text(&items[*index].name).show_ui(ui, |ui| {
                        for (i, e) in items.iter().enumerate() {
                            ui.selectable_value(index, i, format!("{} · {}", i + 1, e.name));
                        }
                    });
                    ui.label("Offset (hex)");
                    ui.add(egui::TextEdit::singleline(offset).desired_width(100.));
                })
            });
        }
    }
}

// Memory regions in a definition pack have no per-region element ID.
// Only offer a shortcut if the pack belongs to one unambiguous memory.
fn region_owner<'a>(p: &'a Project, pack: &'a le_core::maps::Pack) -> Option<&'a str> {
    let mut ids = pack
        .maps
        .iter()
        .map(|m| m.element_id.as_str())
        .chain(pack.symbols.iter().map(|s| s.element_id.as_str()))
        .chain(pack.fault_tables.iter().map(|f| f.element_id.as_str()))
        .filter(|id| !id.is_empty());
    match ids.next() {
        Some(first) if ids.all(|id| id == first) => Some(first),
        None if p.manifest().elements.len() == 1 => Some(&p.active_element().element_id),
        _ => None,
    }
}

#[derive(Default)]
pub(crate) struct Inspector {
    warning: Option<MirrorStatus>,
    pub open: bool,
    mirrors: bool,
    rules: Option<Rules>,
    form: Form,
    review: Option<Review>,
    note: String,
    scroll: Option<usize>,
}
struct MirrorStatus {
    stamp: DocumentStamp,
    checked: Instant,
    modified: Option<(SystemTime, u64)>,
    report: le_core::preflight::Review,
}
impl Inspector {
    fn observe(&mut self, p: &Project, g: &HexGrid) -> &le_core::preflight::Review {
        let changed = self.warning.as_ref().is_none_or(|w| !w.stamp.matches(g, Some(p)));
        if changed || self.warning.as_ref().is_some_and(|w| w.checked.elapsed() >= Duration::from_secs(2)) {
            let modified = p.root().join(mirrors::FILE).metadata().ok().and_then(|m| Some((m.modified().ok()?, m.len())));
            if !changed
                && let Some(w) = self.warning.as_mut()
                && w.modified == modified
            {
                w.checked = Instant::now();
            } else {
                self.warning = Some(MirrorStatus {
                    stamp: DocumentStamp::capture(g, Some(p)),
                    checked: Instant::now(),
                    modified,
                    report: mirrors::check(p, g.image.data()),
                });
            }
        }
        &self.warning.as_ref().unwrap().report
    }

    pub(super) fn status(&mut self, ui: &mut egui::Ui, p: &Project, g: &HexGrid) {
        let report = self.observe(p, g);
        if report.findings.is_empty() {
            return;
        }
        let differences = report.findings.get(&Finding::MirrorDivergence).map_or(0, |g| g.count);
        let label = if differences > 0 { format!("Mirrors differ ({differences})") } else { "Mirrors unchecked".into() };
        let details = report.findings.values().flat_map(|g| g.examples.iter().map(|(_, s)| s.as_str())).collect::<Vec<_>>().join("\n");
        if ui.button(egui::RichText::new(label).color(ui.visuals().warn_fg_color)).on_hover_text(details).clicked() {
            self.open = true;
            self.mirrors = true;
            self.reload(p, g);
        }
    }
    pub(super) fn open_mirrors(&mut self, p: &Project, g: &HexGrid) {
        if !self.open || !self.mirrors {
            self.reload(p, g);
        }
        self.open = true;
        self.mirrors = true;
    }

    fn reload(&mut self, p: &Project, g: &HexGrid) {
        self.warning = None;
        self.review = None;
        self.note.clear();
        self.rules = match Rules::read(p) {
            Ok(r) => Some(r),
            Err(e) => {
                self.note = e;
                None
            }
        };
        self.form = Form {
            from: g.element_index,
            to: g.element_index,
            src: format!("{:X}", g.cursor),
            dst: "0".into(),
            len: "10".into(),
            ..Default::default()
        };
    }
    pub fn show(&mut self, ctx: &egui::Context, p: &Project, g: &mut HexGrid, registry: &Registry) -> Option<(usize, usize)> {
        if !self.open {
            return None;
        }
        let mut open = true;
        let mut jump = None;
        egui::Window::new("Memory explorer").open(&mut open).default_width(735.).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.mirrors, false, "All memories");
                if ui.selectable_value(&mut self.mirrors, true, "Mirror ranges").clicked() {
                    self.reload(p, g);
                }
            });
            ui.separator();
            if self.mirrors {
                if self.rules.is_none() && self.note.is_empty() {
                    self.reload(p, g);
                }
                match self.mirrors_ui(ui, p, g, registry) {
                    Ok(dest) => jump = dest,
                    Err(e) => {
                        self.note = e;
                        self.review = None;
                    }
                }
                if !self.note.is_empty() {
                    ui.label(&self.note);
                }
            } else {
                jump = self.browse(ui, p, g);
            }
        });
        self.open = open;
        if !open {
            self.review = None;
            self.rules = None;
            self.note.clear();
        }
        jump
    }

    fn browse(&mut self, ui: &mut egui::Ui, p: &Project, g: &HexGrid) -> Option<(usize, usize)> {
        let mut jump = None;
        let mut totals = Vec::new();
        let mut rows = 0;
        ui.weak("Read-only working bytes. Select a local offset to open it in the editor.");
        let packs = p
            .pack_list()
            .filter(|(pack, on)| *on && pack.memory.is_some())
            .map(|(pack, _)| (pack, region_owner(p, pack)))
            .collect::<Vec<_>>();
        if packs.iter().any(|(_, owner)| owner.is_none()) {
            ui.weak("Regions from packs without a unique memory are omitted.");
        }
        egui::ScrollArea::vertical().id_salt("regions").max_height(148.).show(ui, |ui| {
            for (i, e) in p.manifest().elements.iter().enumerate() {
                let start = rows;
                let len = bytes(p, g, i).unwrap_or_default().len();
                rows += len.div_ceil(16);
                totals.push(rows);
                ui.push_id(i, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(format!("{} · {} · {} B", i + 1, e.name, len)).on_hover_text(&e.element_id).clicked() {
                            self.scroll = Some(start);
                        }
                        for region in &e.regions {
                            if let Backing::Image { offset, .. } = region.backing
                                && ui
                                    .small_button(format!("{:?} · {:X}", region.kind, offset))
                                    .on_hover_text(format!("CPU 0x{:X} · {} bytes", region.start, region.length))
                                    .clicked()
                            {
                                jump = Some((i, offset as usize));
                            }
                        }
                        for (pack, owner) in &packs {
                            if *owner == Some(e.element_id.as_str())
                                && let Some(memory) = pack.memory.as_ref()
                            {
                                for region in &memory.regions {
                                    if region.length > 0
                                        && !region.name.trim().is_empty()
                                        && region.file_offset.checked_add(region.length).is_some_and(|end| end <= len as u64)
                                        && ui
                                            .small_button(&region.name)
                                            .on_hover_text(format!("{} · 0x{:X}", pack.name, region.file_offset))
                                            .clicked()
                                    {
                                        jump = Some((i, region.file_offset as usize));
                                    }
                                }
                            }
                        }
                    })
                });
            }
        });
        let height = ui.text_style_height(&egui::TextStyle::Monospace).max(18.);
        let mut scroll = egui::ScrollArea::both().id_salt("all-memory-rows").max_height(420.);
        if let Some(row) = self.scroll.take() {
            scroll = scroll.vertical_scroll_offset((height + ui.spacing().item_spacing.y) * row as f32);
        }
        scroll.show_rows(ui, height, rows, |ui, range| {
            for row in range {
                let i = totals.partition_point(|&n| n <= row);
                if i >= totals.len() {
                    break;
                }
                let offset = (row - if i == 0 { 0 } else { totals[i - 1] }) * 16;
                let data = bytes(p, g, i).unwrap_or_default();
                let e = &p.manifest().elements[i];
                let Some(chunk) = data.get(offset..data.len().min(offset + 16)) else { continue };
                let text = chunk.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ");
                let label =
                    format!("{} {} · {:14}  {offset:08X}   {text}", i + 1, e.element_id, e.name.chars().take(14).collect::<String>());
                if ui
                    .selectable_label(i == g.element_index && g.cursor / 16 == offset / 16, egui::RichText::new(label).monospace())
                    .on_hover_text(&e.element_id)
                    .clicked()
                {
                    jump = Some((i, offset));
                }
            }
        });
        jump
    }

    pub fn pending_rule(&self) -> Option<Rule> {
        self.review.as_ref().filter(|_| self.mirrors).map(|r| r.rule.clone())
    }
    pub fn reopen(&mut self, rule: Option<Rule>, p: &Project, g: &HexGrid, registry: &Registry) {
        self.open = true;
        self.mirrors = rule.is_some();
        if let Some(rule) = rule {
            self.reload(p, g);
            if self.rules.is_none() {
                return;
            }
            if let Ok(form) = Form::for_rule(p, &rule) {
                self.form = form;
            }
            match rule.review(p, g, registry) {
                Ok(r) => self.review = Some(r),
                Err(e) => self.note = e,
            }
        }
    }

    fn mirrors_ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        g: &mut HexGrid,
        registry: &Registry,
    ) -> Result<Option<(usize, usize)>, String> {
        if ui.small_button("Reload list").clicked() {
            self.reload(p, g);
        }
        let Some(file) = &mut self.rules else { return Ok(None) };
        ui.weak("Review working bytes only. No automatic writes. Switch to the destination before applying.");
        let mut remove = None;
        let mut choose = None;
        egui::ScrollArea::vertical().id_salt("pairs").max_height(160.).show(ui, |ui| {
            for (n, rule) in file.rules.iter().enumerate() {
                ui.push_id(n, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("Review").clicked() {
                            choose = Some(rule.clone());
                        }
                        ui.label(&rule.name);
                        ui.monospace(format!(
                            "{} + {:X} → {} + {:X} · {:X}h",
                            rule.from.element, rule.from.offset, rule.to.element, rule.to.offset, rule.length
                        ));
                        if ui.add_enabled(p.is_writable(), egui::Button::new("Remove")).clicked() {
                            remove = Some(n);
                        }
                    })
                });
            }
        });
        if let Some(n) = remove {
            let mut next = file.clone();
            next.rules.remove(n);
            next.save(p, file)?;
            self.warning = None;
            *file = next;
            self.review = None;
            self.note.clear();
            return Ok(None);
        }
        if !file.rules.is_empty() && ui.button("Check all pairs").clicked() {
            self.review = None;
            self.note = file
                .rules
                .iter()
                .map(|rule| {
                    let result = rule.review(p, g, registry).map(|r| counted(r.count, "differing byte")).unwrap_or_else(|e| e);
                    format!("{} · {}", rule.name, result)
                })
                .collect::<Vec<_>>()
                .join("\n");
        }
        ui.separator();
        self.form.edit(ui, p);
        let (preview, save) = ui
            .horizontal(|ui| {
                (ui.button("Preview pair").clicked(), ui.add_enabled(p.is_writable(), egui::Button::new("Save pair")).clicked())
            })
            .inner;
        if preview || save {
            choose = Some(self.form.value(p)?);
        }
        if let Some(rule) = choose {
            let review = rule.review(p, g, registry)?;
            self.form = Form::for_rule(p, &rule)?;
            if save {
                if file.rules.iter().any(|x| x.name.eq_ignore_ascii_case(&rule.name)) {
                    return Err("Choose a unique mirror name.".into());
                }
                let mut next = file.clone();
                next.rules.push(rule);
                next.save(p, file)?;
                self.warning = None;
                *file = next;
            }
            self.note.clear();
            self.review = Some(review);
        }
        let Some(review) = &self.review else { return Ok(None) };
        ui.separator();
        let rule = &review.rule;
        ui.strong(format!("{} · {} of {}", rule.name, counted(review.count, "difference"), counted(rule.length, "byte")));
        ui.label(format!("{} + {:X} → {} + {:X}", rule.from.element, rule.from.offset, rule.to.element, rule.to.offset));
        if review.count == 0 {
            return Ok(None);
        }
        egui::ScrollArea::vertical().id_salt("diff").max_height(160.).show(ui, |ui| {
            for (k, (a, b)) in review.source.iter().zip(&review.before).enumerate().filter(|(_, (a, b))| a != b).take(128) {
                ui.monospace(format!("source {:08X}   destination {:08X}    {b:02X} → {a:02X}", rule.from.offset + k, rule.to.offset + k));
            }
            if review.count > 128 {
                ui.weak("Showing the first 128 changes.");
            }
        });
        if g.element_index != review.target {
            if ui.button("Open destination for a fresh review").clicked() {
                return Ok(Some((review.target, rule.to.offset)));
            }
        } else if ui
            .add_enabled(p.is_writable(), egui::Button::new(format!("Copy {} to {}", counted(review.count, "difference"), rule.to.element)))
            .clicked()
        {
            self.review.take().unwrap().apply(p, g, registry)?;
            self.note = "Copied as one edit. Use Undo to revert.".into();
        } else if ui.button("Discard review").clicked() {
            self.review = None;
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests;
