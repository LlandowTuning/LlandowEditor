//! Help > What's new: the change list of released versions, read from the
//! `CHANGELOG.md` the program was built with, so it reads offline. The first
//! start of a newer version than the one last seen on this computer offers it
//! in a small notice.

use std::path::Path;

use eframe::egui;
use le_ui::dialog;

use crate::app::settings::Settings;

const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");

/// `major.minor.patch`, compared as numbers.
pub(crate) type Version = [u64; 3];

/// `None` for anything that is not three numbers.
pub(crate) fn version(text: &str) -> Option<Version> {
    let mut fields = text.split('.').map(|f| f.parse().ok());
    let v = [fields.next()??, fields.next()??, fields.next()??];
    fields.next().is_none().then_some(v)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Line {
    Heading(String),
    Bullet(String),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Release {
    pub(crate) version: Version,
    /// The heading as written, such as `0.0.12 - 2026-12-31`.
    pub(crate) title: String,
    pub(crate) lines: Vec<Line>,
}

/// The released versions of a change list, newest first. A section under any
/// `##` heading that does not start with a version number ("Unreleased", a
/// damaged heading) is left out whole.
pub(crate) fn parse(text: &str) -> Vec<Release> {
    let mut releases: Vec<Release> = Vec::new();
    let mut inside = false;
    // Whether an indented line carries on from the line before.
    let mut open = false;
    for line in text.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            let release = release_heading(heading);
            inside = release.is_some();
            releases.extend(release);
            open = false;
            continue;
        }
        let Some(release) = releases.last_mut().filter(|_| inside) else { continue };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            open = false;
        } else if let Some(heading) = trimmed.strip_prefix("### ") {
            release.lines.push(Line::Heading(plain(heading)));
            open = false;
        } else if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            release.lines.push(Line::Bullet(plain(item)));
            open = true;
        } else if open && let Some(Line::Bullet(before) | Line::Text(before)) = release.lines.last_mut() {
            before.push(' ');
            before.push_str(&plain(trimmed));
        } else if !(trimmed.starts_with('[') && trimmed.contains("]: ")) {
            release.lines.push(Line::Text(plain(trimmed)));
            open = true;
        }
    }
    releases.sort_by_key(|r| std::cmp::Reverse(r.version));
    releases
}

/// `[0.0.12] - 2026-12-31`, `0.0.12` or `v0.0.12`.
fn release_heading(heading: &str) -> Option<Release> {
    let heading = heading.trim();
    let number = heading.split_whitespace().next()?.trim_start_matches('[').trim_end_matches(']').trim_start_matches('v');
    Some(Release { version: version(number)?, title: heading.replace(['[', ']'], ""), lines: Vec::new() })
}

/// The text without the marks for bold and code, which are not drawn.
fn plain(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}

/// What the window lists, and what it says above the list.
#[derive(Debug, PartialEq)]
pub(crate) struct Shown<'a> {
    pub(crate) note: Option<String>,
    pub(crate) releases: Vec<&'a Release>,
}

/// From the Help menu (`after` is `None`): everything. From the notice after
/// an update: each version after the last one seen, up to this build. When
/// the list has none of those, it says so and gives the newest entry there is.
pub(crate) fn shown<'a>(releases: &'a [Release], after: Option<Version>, build: Version) -> Shown<'a> {
    let name = format!("{}.{}.{}", build[0], build[1], build[2]);
    if releases.is_empty() {
        return Shown { note: Some("This build has no notes for a released version.".into()), releases: Vec::new() };
    }
    let Some(after) = after else { return Shown { note: None, releases: releases.iter().collect() } };
    let new: Vec<_> = releases.iter().filter(|r| r.version > after && r.version <= build).collect();
    if new.is_empty() {
        let note = format!("There are no notes for version {name}. These are the newest there are.");
        return Shown { note: Some(note), releases: releases.iter().take(1).collect() };
    }
    Shown { note: None, releases: new }
}

/// The notice that the editor was updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    /// The version last seen; `None` when an earlier build did not record it.
    since: Option<Version>,
}

/// Record that `build` has started here and say whether to announce it.
/// `used_before`: there was a settings file, so this is not a first install.
/// Nothing is announced unless the record could be stored, so a file that
/// cannot be written does not bring the notice back at every start.
pub(crate) fn at_start(settings: &mut Settings, used_before: bool, build: &str, store: impl FnOnce(&Settings) -> bool) -> Option<Notice> {
    let now = version(build)?;
    let seen = settings.last_seen_version.as_deref().and_then(version);
    if seen.is_some_and(|seen| seen >= now) {
        return None;
    }
    // Unreadable settings say nothing about what was seen.
    let announce = used_before && !settings.unreadable_now;
    settings.last_seen_version = Some(build.to_string());
    (store(settings) && announce).then_some(Notice { since: seen })
}

/// Write the settings to `file` now; false when that failed. The ordinary
/// saves report why.
pub(crate) fn store(settings: &Settings, file: Option<&Path>) -> bool {
    file.is_some_and(|file| file.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && settings.save_to(file).is_ok())
}

#[derive(Default)]
pub(crate) struct WhatsNew {
    pub(crate) notice: Option<Notice>,
    open: bool,
    /// Only versions after this one, when the window was opened from the notice.
    after: Option<Version>,
    /// Read when the window opens, not every frame.
    releases: Vec<Release>,
}

impl WhatsNew {
    /// Help > What's new.
    pub(crate) fn open(&mut self) {
        self.open_after(None);
    }

    fn open_after(&mut self, after: Option<Version>) {
        self.open = true;
        self.after = after;
        self.releases = parse(CHANGELOG);
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context) {
        self.announce(ctx);
        if !self.open {
            return;
        }
        let build = version(crate::BUILD).unwrap_or_default();
        let shown = shown(&self.releases, self.after, build);
        let modal = dialog::modal(ctx, egui::Id::unique(("whats-new", ctx.viewport_id()))).show(ctx, |ui| window(ui, &shown));
        if modal.inner || modal.should_close() {
            self.open = false;
        }
    }
}

impl WhatsNew {
    /// The small box in the corner. It takes no keyboard focus and waits
    /// until it is used or closed.
    fn announce(&mut self, ctx: &egui::Context) {
        let Some(notice) = self.notice.clone() else { return };
        let (mut read, mut dismiss) = (false, false);
        egui::Area::new(egui::Id::unique(("updated-notice", ctx.viewport_id())))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-12., -40.))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("Updated to {}", crate::BUILD));
                        read = ui.button("What's new").clicked();
                        dismiss = crate::kit::icon_button(ui, crate::chrome::icon::CLOSE, "Dismiss notice", true, false).clicked();
                    });
                });
            });
        if read {
            // With no version on record, this build's notes are the news.
            let build = version(crate::BUILD).unwrap_or_default();
            self.open_after(Some(notice.since.unwrap_or_else(|| just_before(build))));
        }
        if read || dismiss {
            self.notice = None;
        }
    }
}

/// The greatest version below `v`, for "only `v` itself".
fn just_before([major, minor, patch]: Version) -> Version {
    if patch > 0 {
        [major, minor, patch - 1]
    } else if minor > 0 {
        [major, minor - 1, u64::MAX]
    } else {
        [major.saturating_sub(1), u64::MAX, u64::MAX]
    }
}

/// The window's content; true when Close is pressed.
fn window(ui: &mut egui::Ui, shown: &Shown) -> bool {
    let screen = ui.ctx().content_rect().size();
    ui.set_width((screen.x - 48.).clamp(200., 620.));
    ui.heading("What's new");
    if let Some(note) = &shown.note {
        ui.add(egui::Label::new(note).wrap());
    }
    let height = (screen.y - 160.).clamp(100., 520.);
    egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
        for release in &shown.releases {
            ui.add_space(8.);
            dialog::heading(ui, &format!("Version {}", release.title));
            for line in &release.lines {
                match line {
                    Line::Heading(text) => {
                        ui.add_space(4.);
                        ui.strong(text);
                    }
                    Line::Bullet(text) => {
                        ui.horizontal_top(|ui| {
                            ui.label("•");
                            ui.add(egui::Label::new(text).wrap());
                        });
                    }
                    Line::Text(text) => {
                        ui.add(egui::Label::new(text).wrap());
                    }
                }
            }
        }
    });
    let mut close = false;
    dialog::actions(ui, |ui| close = dialog::primary(ui, "Close", true).clicked());
    close
}

#[cfg(test)]
mod tests;
