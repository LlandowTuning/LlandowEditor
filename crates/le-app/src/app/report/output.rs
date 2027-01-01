//! Where a made PDF goes: to a file the user names, or to the system to print.
//! The editor has no printer code of its own.
use crate::project::versions::open_in_system;
use eframe::egui;
use le_core::project::{Project, fsio};
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// What the system is asked to do with the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    Print,
    Open,
}

/// Why the system did not take the file.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// No program on this computer offers to print a PDF.
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    NoPrintCommand,
    Failed(String),
}

/// Whether the system has a print action for a file.
const CAN_PRINT: bool = cfg!(all(windows, target_arch = "x86_64"));
/// The start of the name of every file made for printing.
const PREFIX: &str = "llandoweditor-print-";
/// How long a file made for printing is left for the viewer to read.
const KEPT: Duration = Duration::from_secs(24 * 60 * 60);

/// Ask the system to print `file`. Where it cannot, the file is opened instead
/// and the words say so.
pub(crate) fn hand_off(file: &Path, can_print: bool, mut run: impl FnMut(&Path, Verb) -> Result<(), Refused>) -> Result<String, String> {
    let words = |e| match e {
        #[cfg(any(test, all(windows, target_arch = "x86_64")))]
        Refused::NoPrintCommand => "The system has no program that opens a PDF. Use Save as PDF… instead.".to_string(),
        Refused::Failed(why) => why,
    };
    if can_print {
        match run(file, Verb::Print) {
            Ok(()) => return Ok("Sent to the system to print.".into()),
            #[cfg(any(test, all(windows, target_arch = "x86_64")))]
            Err(Refused::NoPrintCommand) => {
                run(file, Verb::Open).map_err(words)?;
                return Ok("Your PDF viewer has no print command, so the PDF was opened. Print it from there.".into());
            }
            Err(e) => return Err(words(e)),
        }
    }
    run(file, Verb::Open).map_err(words)?;
    Ok("The PDF was opened. Print it from the viewer.".into())
}

/// Write the bytes to a new file in `dir` for the system to print, and drop the
/// ones written more than a day ago.
pub(crate) fn print_file(dir: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    let failed = |e: std::io::Error| format!("Could not write the file to print. {e}");
    for old in std::fs::read_dir(dir).map_err(failed)?.flatten() {
        let ours = old.file_name().to_string_lossy().starts_with(PREFIX);
        let stale = old.metadata().and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|a| a > KEPT));
        if ours && stale {
            // One still open in a viewer stays for the next time.
            let _ = std::fs::remove_file(old.path());
        }
    }
    let mut file = tempfile::Builder::new().prefix(PREFIX).suffix(".pdf").tempfile_in(dir).map_err(failed)?;
    file.write_all(bytes).and_then(|()| file.as_file().sync_all()).map_err(failed)?;
    file.into_temp_path().keep().map_err(|e| failed(e.error))
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn system(file: &Path, verb: Verb) -> Result<(), Refused> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    use windows::core::{PCWSTR, w};
    if verb == Verb::Open {
        return open_in_system(file).map_err(Refused::Failed);
    }
    let path: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the path ends in a NUL and lives until the call returns.
    let code = unsafe { ShellExecuteW(None, w!("print"), PCWSTR(path.as_ptr()), None, None, SW_SHOWNORMAL) }.0 as usize;
    match code {
        // SE_ERR_ASSOCINCOMPLETE and SE_ERR_NOASSOC.
        27 | 31 => Err(Refused::NoPrintCommand),
        0..=32 => Err(Refused::Failed(format!("The system could not print the file (error {code})."))),
        _ => Ok(()),
    }
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn system(file: &Path, _: Verb) -> Result<(), Refused> {
    open_in_system(file).map_err(Refused::Failed)
}

/// Make the document, write it where the system can read it and ask to print it.
fn print(bytes: &[u8]) -> Result<String, String> {
    // A test that presses "Print" stops here: nothing is sent to the system.
    if cfg!(test) {
        return Err("Tests do not print.".into());
    }
    hand_off(&print_file(&std::env::temp_dir(), bytes)?, CAN_PRINT, system)
}

/// The "Print" and "Save as PDF…" buttons of a print window. `make` builds the
/// document when one of them is pressed; `message` says what came of it.
pub(crate) fn buttons(ui: &mut egui::Ui, enabled: bool, stem: &str, message: &mut String, make: impl FnOnce() -> Result<Vec<u8>, String>) {
    let (mut to_printer, mut save) = (false, false);
    ui.horizontal(|ui| {
        to_printer = ui.add_enabled(enabled, egui::Button::new("Print")).clicked();
        save = ui.add_enabled(enabled, egui::Button::new("Save as PDF…")).clicked();
    });
    if to_printer {
        *message = make().and_then(|bytes| print(&bytes)).unwrap_or_else(|e| e);
    } else if save && let Some(path) = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).set_file_name(file_name(stem)).save_file() {
        let path = if path.extension().is_none() { path.with_extension("pdf") } else { path };
        *message = match make().and_then(|bytes| super::write_new(&path, &bytes)) {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => e,
        };
    }
}

/// The name offered for a saved PDF: `stem` without what a file name cannot hold.
pub(crate) fn file_name(stem: &str) -> String {
    let clean: String = stem.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '-' } else { c }).take(80).collect();
    let clean = clean.trim_matches([' ', '.']);
    format!("{}.pdf", if clean.is_empty() { "print" } else { clean })
}

/// The project, memory and version a printed page belongs to.
pub(crate) fn belongs_to(p: &Project, data: &[u8]) -> Vec<(String, String)> {
    let element = p.active_element();
    let working = p.version(&p.versions().working_base_version_id);
    let version = working.map_or_else(
        || "Unknown".to_string(),
        |v| {
            let unsaved = v.elements.get(&element.element_id).is_none_or(|e| e.sha256 != fsio::sha256_hex(data));
            if unsaved { format!("{} + unsaved edits", v.name) } else { v.name.clone() }
        },
    );
    vec![("Project".into(), p.manifest().name.clone()), ("Memory".into(), element.name.clone()), ("Version".into(), version)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_asks_the_system_to_print_and_falls_back_to_opening() {
        let file = Path::new("a.pdf");
        let run = |can_print, answer: fn(Verb) -> Result<(), Refused>| {
            let mut asked = vec![];
            let said = hand_off(file, can_print, |f, verb| {
                assert_eq!(f, file);
                asked.push(verb);
                answer(verb)
            });
            (asked, said)
        };
        let (asked, said) = run(true, |_| Ok(()));
        assert_eq!((asked, said.unwrap().as_str()), (vec![Verb::Print], "Sent to the system to print."));
        let (asked, said) = run(false, |_| Ok(()));
        assert_eq!(asked, [Verb::Open]);
        assert_eq!(said.unwrap(), "The PDF was opened. Print it from the viewer.");
        let (asked, said) = run(true, |v| if v == Verb::Print { Err(Refused::NoPrintCommand) } else { Ok(()) });
        assert_eq!(asked, [Verb::Print, Verb::Open]);
        assert!(said.unwrap().starts_with("Your PDF viewer has no print command"));
        let (_, said) = run(true, |_| Err(Refused::NoPrintCommand));
        assert_eq!(said.unwrap_err(), "The system has no program that opens a PDF. Use Save as PDF… instead.");
        let (asked, said) = run(true, |_| Err(Refused::Failed("no".into())));
        assert_eq!((asked, said.unwrap_err().as_str()), (vec![Verb::Print], "no"));
    }

    #[test]
    fn tests_never_reach_the_system_print_action() {
        assert_eq!(print(b"%PDF").unwrap_err(), "Tests do not print.");
    }

    #[test]
    fn the_file_to_print_is_new_each_time_and_old_ones_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("llandoweditor-print-old.pdf");
        let other = dir.path().join("other.pdf");
        for path in [&old, &other] {
            let file = std::fs::File::create(path).unwrap();
            file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(48 * 60 * 60)).unwrap();
        }
        let a = print_file(dir.path(), b"one").unwrap();
        let b = print_file(dir.path(), b"two").unwrap();
        assert_ne!(a, b);
        assert!(a.extension().unwrap() == "pdf" && std::fs::read(&a).unwrap() == b"one");
        assert!(!old.exists() && other.exists() && a.exists());
    }

    #[test]
    fn a_saved_pdf_is_offered_a_name_the_system_accepts() {
        assert_eq!(file_name("KFZW / 2: \"warm\"?"), "KFZW - 2- -warm--.pdf");
        assert_eq!(file_name(" . "), "print.pdf");
    }
}
