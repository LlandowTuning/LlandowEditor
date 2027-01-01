//! The export review is modal. Only the central report scrolls, keeping
//! confirmation, cancellation and the destination within reach.

use eframe::egui::{self, Align, Align2, Frame, Label, Layout, Margin, RichText, Sense, Stroke, Ui, vec2};
use le_core::preflight::Group;

use super::{CHECKSUM_ACCEPT, CHECKSUM_WARNING, ExportAction, ExportAsk, FileFormat, Finding, Review};
use crate::chrome::{icon, semibold};
use crate::kit;
use crate::theme::pal;

fn pad(x: i8, y: i8) -> Frame {
    Frame::new().inner_margin(Margin::symmetric(x, y))
}

fn panel() -> Frame {
    let p = pal();
    pad(16, 13).fill(p.surface).corner_radius(8).stroke(Stroke::new(1.0, p.line))
}

fn line(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1., pal().line));
}

fn bytes(n: usize) -> String {
    if n >= 1 << 20 {
        format!("{:.2} MiB", n as f64 / 1_048_576.)
    } else if n >= 1024 {
        format!("{:.1} KiB", n as f64 / 1024.)
    } else {
        format!("{n} bytes")
    }
}

fn mark(ui: &mut Ui, symbol: char, size: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    kit::glyph(ui, r.center(), symbol, size - 2., pal().accent);
}

fn number(n: usize) -> String {
    let digits = n.to_string();
    let mut result = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            result.push(',');
        }
        result.push(c);
    }
    result
}

fn counts(ui: &mut Ui, review: &Review) {
    let p = pal();
    let unit = |n, one, many| if n == 1 { one } else { many };
    let summary = format!(
        "Compared with Original  ·  {} changed {}  ·  {} changed {}  ·  {} unmapped {}",
        review.changed_bytes,
        unit(review.changed_bytes, "byte", "bytes"),
        review.changed_maps,
        unit(review.changed_maps, "map", "maps"),
        review.unmapped_bytes,
        unit(review.unmapped_bytes, "byte", "bytes")
    );
    let w = ui.available_width();
    if w < 382. {
        ui.label(summary);
        return;
    }
    let (rect, response) = ui.allocate_exact_size(vec2(w, 58.), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &summary));
    let paint = ui.painter();
    paint.rect_filled(rect, 6., p.accent.gamma_multiply(0.055));
    let step = w / 3.;
    for (i, (label, value)) in
        [("Changed maps", review.changed_maps), ("Changed bytes", review.changed_bytes), ("Unmapped bytes", review.unmapped_bytes)]
            .into_iter()
            .enumerate()
    {
        let left = rect.left() + step * i as f32;
        if i > 0 {
            paint.vline(left, (rect.top() + 11.)..=(rect.bottom() - 11.), Stroke::new(1., p.border));
        }
        let pos = egui::pos2(left + 14., rect.center().y);
        let ink = if i == 2 && value != 0 { p.warning() } else { p.ink };
        paint.text(pos + vec2(0., -9.), Align2::LEFT_CENTER, number(value), semibold(if step < 150. { 17. } else { 20. }), ink);
        paint.text(pos + vec2(0., 12.), Align2::LEFT_CENTER, label, egui::FontId::proportional(12.), p.muted);
    }
    response.on_hover_text("Counts compare this image with Original. Unmapped bytes contain changes outside enabled map fields and axes.");
}

pub(crate) fn finding_label(kind: Finding) -> &'static str {
    match kind {
        Finding::InvalidDefinition => "Invalid map definitions",
        Finding::NonFinite => "Non-finite values",
        Finding::OutsideBounds => "Values outside map bounds",
        Finding::AxisOrder => "Repeated or out-of-order axis points",
        Finding::ReadOnly => "Read-only maps changed",
        Finding::StorageLimit => "Values at a storage limit",
        Finding::LargeChange => "Large changes",
        Finding::PotentialMap => "Unconfirmed maps changed",
        Finding::MirrorDivergence => "Mirror pairs that differ",
        Finding::MirrorUnchecked => "Mirror checks incomplete",
        Finding::OutsideChecksum => "Changed bytes outside checksum coverage",
        Finding::Unmapped => "Ranges outside enabled maps and axes",
    }
}

fn finding(ui: &mut Ui, title: &str, kind: Finding, group: &Group, inspect: &mut Option<usize>) {
    let p = pal();
    let label = finding_label(kind);
    let id = ui.make_persistent_id((title, kind));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 35.), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{label} ({})", group.count)));
    if response.clicked() {
        state.toggle(ui);
    }
    let open = state.is_open();
    let paint = ui.painter();
    if response.hovered() || open {
        paint.rect_filled(r, 5., if response.hovered() { p.hover_flat } else { p.face });
    }
    kit::focus_ring(ui, &response);
    kit::glyph(ui, r.left_center() + vec2(15., 0.), icon::WARNING, 14., p.warning());
    let count = number(group.count);
    let face = semibold(13.);
    let count_w = paint.layout_no_wrap(count.clone(), face.clone(), p.ink).size().x + 16.;
    let badge = egui::Rect::from_center_size(r.right_center() - vec2(32. + count_w / 2., 0.), vec2(count_w, 21.));
    paint.rect_filled(badge, 5., p.warning().gamma_multiply(0.11));
    paint.text(badge.center(), Align2::CENTER_CENTER, count, face, p.warning());
    kit::glyph(ui, r.right_center() - vec2(14., 0.), if open { icon::UP } else { icon::DOWN }, 11., p.muted);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let text = paint.layout_job(egui::text::LayoutJob {
        wrap: egui::text::TextWrapping { max_width: (badge.left() - r.left() - 38.).max(20.), max_rows: 1, ..Default::default() },
        ..egui::text::LayoutJob::simple_singleline(label.into(), font, p.ink)
    });
    paint.galley(r.left_center() + vec2(30., -text.size().y / 2.), text, p.ink);
    response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("{label} ({})", group.count));
    state.show_body_unindented(ui, |ui| {
        pad(10, 7).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.;
            let reason = match kind {
                Finding::LargeChange => Some("At least 50% of a nonzero Original value or half the integer storage range."),
                Finding::OutsideChecksum => Some("A passing checksum cannot confirm changes outside its configured ranges."),
                Finding::Unmapped => Some("These changes can include checksum bytes, padding or fields outside the enabled definitions."),
                _ => None,
            };
            if let Some(reason) = reason {
                ui.weak(reason);
            }
            for (offset, text) in &group.examples {
                ui.horizontal_top(|ui| {
                    if let Some(at) = offset {
                        let label = RichText::new(format!("0x{at:08X}")).monospace().color(p.accent);
                        if ui.link(label).on_hover_text("Cancel export and go to this offset").clicked() {
                            *inspect = Some(*at);
                        }
                    }
                    ui.add(Label::new(text).wrap());
                });
            }
            if group.count > group.examples.len() {
                ui.weak(format!("Showing the first {} of {}.", group.examples.len(), number(group.count)));
            }
        });
    });
}

pub(crate) fn show_review(ui: &mut Ui, title: &str, review: &Review, inspect: &mut Option<usize>) {
    let p = pal();
    ui.scope(|ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.;
        let width = ui.available_width();
        let long_title = title != "Pre-export checks";
        ui.horizontal(|ui| {
            mark(ui, icon::DIFF, 18.);
            ui.add(Label::new(RichText::new(title).font(semibold(16.)).color(p.ink)).wrap());
            if width >= if long_title { 595. } else { 505. } {
                ui.label(RichText::new("Compared with Original").small().color(p.muted));
            }
            if width >= if long_title { 430. } else { 325. } {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let count = review.findings.values().map(|g| g.count).sum::<usize>();
                    match count {
                        0 => kit::chip(ui, icon::CHECK, "No findings", p.success()),
                        1 => kit::chip(ui, icon::WARNING, "1 finding", p.warning()),
                        n => kit::chip(ui, icon::WARNING, &format!("{} findings", number(n)), p.warning()),
                    }
                });
            }
        });
        if review.changed_bytes == 0 {
            ui.label("Identical to Original.");
            return;
        }
        counts(ui, review);
        if let Some(c) = review.coverage {
            ui.label(format!("Checksum changes   {} covered  ·  {} uncovered  ·  {} storage bytes", c.covered, c.uncovered, c.storage));
            if c.uncertain {
                ui.colored_label(p.warning(), "Counts are provisional. Check provider availability and block ranges.");
            }
        }
        if review.findings.is_empty() {
            ui.label("No issues flagged in the enabled maps.");
            return;
        }
        ui.spacing_mut().item_spacing.y = 1.;
        for (i, (&kind, group)) in review.findings.iter().enumerate() {
            if i != 0 {
                line(ui);
            }
            finding(ui, title, kind, group, inspect);
        }
        ui.add_space(5.);
        ui.add(
            Label::new(
                RichText::new("Expand a finding to review it. Selecting an offset closes export and opens the hex view.")
                    .small()
                    .color(p.muted),
            )
            .wrap(),
        );
    });
}

impl ExportAsk {
    fn destination(&self, ui: &mut Ui, len: usize, compact: bool) -> bool {
        let p = pal();
        let splitting = self.split.as_ref().is_some_and(|s| s.enabled);
        let name = if splitting {
            format!("{} · LOW / HIGH", self.path.file_stem().unwrap_or_default().to_string_lossy())
        } else {
            self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
        };
        let mut close = false;
        pad(20, if compact { 10 } else { 16 })
            .fill(p.surface)
            .corner_radius(egui::CornerRadius { nw: 11, ne: 11, ..Default::default() })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (tile, _) = ui.allocate_exact_size(vec2(40., 40.), Sense::hover());
                    ui.painter().rect_filled(tile, 9., p.accent);
                    kit::glyph(ui, tile.center(), icon::SAVE, 21., p.on_accent);
                    ui.add_space(4.);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.;
                        let width = ui.available_width();
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Export file").font(semibold(20.)).color(p.ink));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                close = kit::icon_button(ui, icon::CLOSE, "Close export", true, false).clicked();
                                if width > 330. {
                                    let kind = if splitting { "Two chips" } else { self.format.label() };
                                    kit::chip(ui, if splitting { icon::CHIP } else { icon::DOCUMENT }, kind, p.accent);
                                    ui.label(RichText::new(bytes(len)).color(p.muted)).on_hover_text(format!("{len} bytes"));
                                }
                            });
                        });
                        ui.horizontal(|ui| {
                            ui.set_max_width(width);
                            ui.add(Label::new(RichText::new(&name).font(semibold(14.)).color(p.ink)).truncate()).on_hover_text(&name);
                            if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty())
                                && ui.available_width() > 75.
                            {
                                let folder = parent.display().to_string();
                                ui.label(RichText::new("·").color(p.muted));
                                ui.add(Label::new(RichText::new(&folder).color(p.muted)).truncate()).on_hover_text(folder);
                            }
                        });
                        if width <= 330. {
                            ui.weak(format!("{}  ·  {}", self.format.label(), bytes(len)));
                        }
                    });
                });
            });
        close
    }

    fn settings(&mut self, ui: &mut Ui, len: usize) -> Option<u32> {
        if self.format == FileFormat::Binary {
            if let Some(split) = &mut self.split {
                return panel()
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 6.;
                        split.show(ui).then_some(0)
                    })
                    .inner;
            }
            return Some(0);
        }
        panel()
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    mark(ui, icon::GOTO, 17.);
                    let title = ui.label(RichText::new("Data address (hex)").font(semibold(14.)));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.base)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(112.)
                            .margin(Margin::symmetric(8, 4)),
                    )
                    .labelled_by(title.id);
                });
                if self.ranges == 0 {
                    ui.label("No saved record layout. Enter the first data address to write every byte.");
                }
                if let Some(entry) = self.entry {
                    ui.label(format!("Execution start stays at 0x{entry:X} even if the data address changes."));
                } else {
                    ui.weak("No execution start record.");
                }
                let parsed = self.base.trim().trim_start_matches("0x").trim_start_matches("0X").trim_start_matches('$');
                let base = u32::from_str_radix(parsed, 16).ok().filter(|b| *b as u64 + len as u64 <= 1 << 32);
                let Some(base) = base else {
                    if !parsed.is_empty() {
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            "Enter a hexadecimal address that keeps the entire image below 4 GiB.",
                        );
                    }
                    return None;
                };
                if self.ranges > 1 && !self.sparse_settings(ui, base, len) {
                    return None;
                }
                Some(base)
            })
            .inner
    }

    fn sparse_settings(&mut self, ui: &mut Ui, base: u32, len: usize) -> bool {
        ui.checkbox(&mut self.include_gaps, "Include gaps and write every byte");
        if self.include_gaps {
            ui.label(format!("Write 0x{base:X} through 0x{:X}.", u64::from(base) + len as u64 - 1));
            return true;
        }
        let mut ranges = self
            .preview
            .iter()
            .map(|&(offset, length)| {
                let start = u64::from(base) + u64::from(offset);
                format!("0x{start:X}–0x{:X}", start + u64::from(length) - 1)
            })
            .collect::<Vec<_>>()
            .join(", ");
        if self.ranges > self.preview.len() {
            ranges.push_str(", …");
        }
        ui.label(format!("Write {} ranges and omit gaps. {ranges}", self.ranges));
        if self.changed_gap {
            ui.colored_label(ui.visuals().error_fg_color, "A gap contains edits. Include gaps to keep them.");
        }
        !self.changed_gap
    }

    fn checksums(&mut self, ui: &mut Ui, valid: bool, checked: bool, inspect: &mut Option<usize>, preview: &mut bool) -> bool {
        let p = pal();
        let mut fix = false;
        panel().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 7.;
            ui.horizontal(|ui| {
                mark(ui, icon::CALC, 18.);
                ui.label(RichText::new("Checksums").font(semibold(16.)).color(p.ink));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.online.as_ref().is_some_and(|c| c.proposes_corrections()) {
                        kit::chip(ui, icon::WARNING, "Corrections proposed", p.warning());
                    } else if !self.cannot_check.is_empty() {
                        kit::chip(ui, icon::WARNING, "Incomplete", p.warning());
                    } else if checked {
                        kit::chip(ui, icon::INFO, "Report available", p.accent);
                    } else {
                        kit::chip(ui, icon::WARNING, "Not checked", p.warning());
                    }
                });
            });
            if let Some(local) = &self.checksums {
                ui.add(Label::new(local).wrap());
            }
            if !self.cannot_check.is_empty() {
                ui.colored_label(p.warning(), "These blocks could not be checked. The file may be unsuitable for the ECU.");
                for why in &self.cannot_check {
                    ui.add(Label::new(RichText::new(why).color(p.warning())).wrap());
                }
            }
            if self.local.as_ref().is_some_and(|c| c.has_blocks()) {
                ui.label("The exported image will be reopened and checked against the configured blocks.");
                if self.local_job.is_some() {
                    ui.label("Checking a corrected copy…");
                    ui.spinner();
                } else if let Some(result) = &self.local_preview {
                    match result {
                        Err(why) => {
                            ui.colored_label(p.warning(), why);
                        }
                        Ok(_) => {
                            if let Some(review) = &self.local_review {
                                show_review(ui, "With local checksum corrections", review, inspect);
                            }
                            ui.checkbox(&mut self.local_only, "Use local corrections in the export only");
                            ui.weak("The working image will stay unchanged.");
                        }
                    }
                } else if !self.online.as_ref().is_some_and(|c| c.has_result()) {
                    *preview = le_ui::dialog::secondary(ui, "Preview local checksum corrections", true).clicked();
                }
            }
            let warning = if !checked && self.local.as_ref().is_some_and(|c| c.has_blocks()) {
                "The configured checks may be incomplete. Verify the final file before writing it to an ECU."
            } else if checked {
                "Checks only cover the reported blocks. Verify the final file before writing it to an ECU."
            } else {
                CHECKSUM_WARNING
            };
            kit::notice(ui, icon::WARNING, p.warning(), warning);
            if !self.local_only
                && self.local_job.is_none()
                && let Some(check) = &mut self.online
            {
                line(ui);
                fix = check.show(ui, self.signed_in, valid && self.accepted, inspect);
                if check.proposes_corrections() {
                    ui.checkbox(&mut self.online_only, "Apply online fixes to the exported file only");
                }
            }
        });
        fix
    }

    fn footer(&mut self, ui: &mut Ui, checked: bool, valid: bool, compact: bool) -> (bool, bool) {
        let p = pal();
        let mut write = false;
        let mut cancel = false;
        let confirm = if checked || self.local.as_ref().is_some_and(|c| c.has_blocks()) {
            "I understand the limits of these checks and take responsibility"
        } else {
            CHECKSUM_ACCEPT
        };
        pad(20, if compact { 10 } else { 14 })
            .fill(p.surface)
            .corner_radius(egui::CornerRadius { sw: 11, se: 11, ..Default::default() })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 10.;
                ui.checkbox(&mut self.accepted, RichText::new(confirm).color(p.ink));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ready = self.accepted && valid;
                    let corrections = self.online.as_ref().is_some_and(|c| c.proposes_corrections());
                    let name = if self.local_only {
                        "Export corrected copy"
                    } else if corrections {
                        "Export as is"
                    } else {
                        "Export"
                    };
                    write = kit::command(ui, icon::SAVE, name, !corrections, ready)
                        .on_disabled_hover_text(if valid {
                            "Confirm the checksum notice first."
                        } else {
                            "Resolve the destination or address first."
                        })
                        .clicked();
                    cancel = ui.add_sized([80., 28.], egui::Button::new("Cancel")).clicked();
                    if ui.available_width() > 245. {
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            mark(ui, icon::HISTORY, 15.);
                            let text = if self.source.as_ref().is_some_and(|s| !s.writable) {
                                "Read-only project · no receipt"
                            } else {
                                "Export receipt saved with project"
                            };
                            ui.add(Label::new(RichText::new(text).small().color(p.muted)).truncate())
                                .on_hover_text("Writable projects record the version, image hash and any reported checksum methods.");
                        });
                    }
                });
            });
        (write, cancel)
    }

    pub fn show(&mut self, ctx: &egui::Context, len: usize) -> Option<ExportAction> {
        let p = pal();
        let size = ctx.content_rect().size();
        let compact = size.y < 610.;
        let width = (size.x - 38.).clamp(260., 710.);
        let id = egui::Id::unique(("export-file", ctx.viewport_id()));
        let frame = Frame::window(&ctx.global_style()).fill(p.face).inner_margin(0).corner_radius(12).stroke(Stroke::new(1., p.border));
        let mut answer = None;
        let mut inspect = None;
        let modal = egui::Modal::new(id).frame(frame).backdrop_color(egui::Color32::from_black_alpha(85)).show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.;
            let checked = self.checksums.is_some() || self.local_only || self.online.as_ref().is_some_and(|c| c.has_result());
            let close = self.destination(ui, len, compact);
            line(ui);
            let reserve = if compact { 179. } else { 222. } + if width < 535. { 42. } else { 0. };
            let height = (size.y - reserve).clamp(68., 610.);
            let mut base = None;
            let mut fix = false;
            let mut preview = false;
            egui::ScrollArea::vertical()
                .id_salt("export-checks")
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    pad(if compact { 12 } else { 18 }, if compact { 10 } else { 14 }).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = if compact { 8. } else { 12. };
                        base = self.settings(ui, len);
                        if let Some(source) = &self.source {
                            panel().show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                match &source.review {
                                    Ok(review) => show_review(ui, "Pre-export checks", review, &mut inspect),
                                    Err(why) => {
                                        kit::notice(ui, icon::WARNING, p.warning(), &format!("Pre-export checks unavailable. {why}"))
                                    }
                                }
                            });
                        }
                        fix = self.checksums(ui, base.is_some(), checked, &mut inspect, &mut preview);
                    });
                });
            line(ui);
            let (write, cancel) = self.footer(ui, checked, base.is_some() && self.local_job.is_none(), compact);
            if close || cancel {
                answer = Some(ExportAction::Cancel);
            } else if preview {
                answer = Some(ExportAction::PreviewLocal);
            } else if (write || fix) && self.accepted && self.local_job.is_none() {
                self.fix = fix;
                answer = base.map(ExportAction::Write);
            }
        });
        if modal.should_close() {
            answer = Some(ExportAction::Cancel);
        }
        inspect.map(ExportAction::Inspect).or(answer)
    }
}

#[cfg(test)]
mod tests;
