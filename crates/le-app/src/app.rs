//! The application shell: start-up, windows, commands, settings and sessions.

mod agent;
pub(crate) mod application;
/// The command line.
pub(crate) mod args;
/// Work off the UI thread that hands back one answer.
pub(crate) mod background;
pub(crate) mod bench;
/// The menu and toolbar commands, and the chrome's state.
pub(crate) mod commands;
pub(crate) mod document;
pub(crate) mod frame;
pub(crate) mod graphics;
pub(crate) mod launch;
pub(crate) mod memory;
pub(crate) mod placing;
pub(crate) mod report;
pub(crate) mod session;
pub(crate) mod settings;
pub(crate) mod shell;
pub(crate) mod start;
/// Starting the window: the eframe options, the crash log and the session's first screen.
pub(crate) mod startup;
pub(crate) mod state;
pub(crate) mod timing;
mod toolbar;
