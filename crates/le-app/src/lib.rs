//! LlandowEditor: the desktop app.
//!
//! Usage:
//!   llandoweditor [file.bin] [--size-mib N] [--no-vsync]
//!   llandoweditor PROJECT.ltproj [OTHER.ltproj ...]
//!   llandoweditor file.bin --new-project PROJECT.ltproj
//!
//! With nothing named, a start window offers Open project, New project from a
//! .bin, or test data. `--size-mib N` (and `--bench`) go straight to a
//! deterministic synthetic image.
//! A project folder opens its working copy, differences shown against the
//! original; typed bytes go to the project journal.
//! Local editing opens independently of sign-in and the background update check. A program
//! that embeds it can pass extensions to [`run`] (an
//! `le_services::ui::ExtensionFactory` each); the first one the user has not
//! blocked and that starts covers the window until it lets the editor show,
//! for instance an account extension's launch check, and a project is then
//! opened or created only after the cover has gone, so a refused check touches
//! no project file. Flags an extension declares are accepted and handed to it.
//!
//! Builds made with the `dev-tools` feature add, for development and
//! measurement only:
//!   --ungated                start no extensions for this run
//!   --bench out.json         scripted benchmark (implies --ungated)
//!
//! Only [`run`] is public; everything else is the application's own.

mod about_ui;
mod app;
mod backup_ui;
mod browser;
mod change_ui;
mod checksum_ui;
mod chrome;
mod clip;
mod colours_ui;
mod compare;
mod csv_file;
mod dataview_ui;
mod find_ui;
mod grid;
mod help;
mod history_ui;
mod inspector;
mod keymap;
mod kit;
mod outgoing_ui;
mod project;
mod selection_look;
mod services;
mod spin;
mod split;
mod strings_ui;
mod updates;
mod whats_new;
pub(crate) const BUILD: &str = env!("LE_BUILD_VERSION");
#[cfg(any(not(test), feature = "render-tests"))]
use le_ui::theme;
/// The look as the tests get it: with the fonts that are built in and none of
/// Windows', so a symbol that only a Windows font has fails a test on Windows
/// too. The picture tests keep the Windows fonts, to show what a user sees.
#[cfg(all(test, not(feature = "render-tests")))]
mod theme {
    pub(crate) use le_ui::theme::*;

    pub(crate) fn apply(ctx: &eframe::egui::Context) {
        apply_built_in_fonts(ctx);
    }
}
mod maps_ui;
mod nav;
mod palette;
mod peek;
mod plot;
mod prefs_ui;
mod proxy;
mod windows;
mod workspace;

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, ViewportCommand};
use le_core::project::Project;
use le_core::{Image, synthetic_image};
use le_services::Services;
use le_services::ui::ExtensionFactory;

use app::args::{ProjectTarget, parse_args};
use app::bench::{Bench, OpenTimings};
use app::startup::run_app;
use grid::HexGrid;
use keymap::Action as KeyAction;
use plot::Plot2D;
#[cfg(test)]
use plot::show_linked;

use app::state::{DeferredFile, DocumentTools, EditorWindow, Screen};
use app::timing::Timing;
use le_ext::package::is_package as is_plugin_package;

/// Run LlandowEditor to the end and return the process's exit code. `extensions`
/// are the extensions on offer, each started unless the user has blocked it
/// (Plugins > Extensions); the open build passes none.
///
/// Usage: `llandoweditor [file.bin | PROJECT.ltproj ...] [--new-project PROJECT.ltproj]
/// [--size-mib N] [--no-vsync]`, plus the options the extensions declare. A bad
/// command line prints the usage and exits with 2.
pub fn run(extensions: Vec<Box<dyn ExtensionFactory>>) -> std::process::ExitCode {
    match run_app(extensions) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e:?}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// UI tests stop on the first settled frame. Allow extra repaints when a busy
/// machine needs more than the four frames egui_kittest gives by default.
#[cfg(test)]
fn test_harness<S>() -> egui_kittest::HarnessBuilder<S> {
    egui_kittest::Harness::builder().with_max_steps(32)
}

#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod offer_flow_tests;
#[cfg(all(test, feature = "render-tests"))]
mod open_bench;
#[cfg(test)]
mod tests;
