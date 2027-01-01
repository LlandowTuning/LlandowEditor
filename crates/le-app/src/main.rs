//! The open LlandowEditor starts without a sign-in. See the library's `run` for usage.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    le_app::run(Vec::new())
}
