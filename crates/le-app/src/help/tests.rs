//! Two checks that keep the pages true as the program changes: what a page
//! points at exists, and every window has been given a page or none.

use std::collections::BTreeSet;
use std::path::Path;

use egui_kittest::Harness;

use super::context::{self, Front, WINDOWS};
use super::markup::{Block, Inline};
use super::pages::{PAGES, PageId};
use super::*;
use crate::keymap;

fn pieces(block: &Block) -> Vec<&Inline> {
    match block {
        Block::Heading { text, .. } | Block::Paragraph(text) => text.iter().collect(),
        Block::Bullets(items) | Block::Numbered(items) => items.iter().flatten().collect(),
        Block::Table { head, rows } => head.iter().chain(rows.iter().flatten()).flatten().collect(),
        Block::Code(_) => Vec::new(),
    }
}

#[test]
fn every_link_and_every_key_in_every_page_leads_somewhere() {
    let keys = Keymap::default();
    for (index, page) in PAGES.iter().enumerate() {
        let file = page.file;
        assert_eq!(page.id as usize, index, "{file} is out of order in PAGES");
        let blocks = &page.id.parsed().blocks;
        assert!(matches!(blocks.first(), Some(Block::Heading { level: 1, .. })), "{file} does not start with its title");
        for piece in blocks.iter().flat_map(pieces) {
            match piece {
                Inline::Key(id) => {
                    let action = Action::from_id(id).unwrap_or_else(|| panic!("{file}: no command has the id {id}"));
                    assert!(!keys.shortcut(action).is_empty(), "{file}: {id} has no key until the user gives it one");
                }
                Inline::Fixed(what) => assert!(keymap::fixed_shortcut(what).is_some(), "{file}: no fixed key is listed as {what}"),
                Inline::Link { target, .. } => {
                    assert!(target.starts_with("https://") || link_page(target).is_some(), "{file}: the link to {target} leads nowhere");
                }
                // A mark that was mistyped is left as words. It would be shown, but as a mistake.
                Inline::Text(text) => {
                    for mark in ["{key", "{fixed", "](", "**", "`"] {
                        assert!(!text.contains(mark), "{file}: {mark} is left over in: {text}");
                    }
                }
                Inline::Bold(_) | Inline::Code(_) => {}
            }
        }
    }
}

/// The arguments of the call whose opening bracket is just before `at`,
/// split at the commas that are outside brackets and quotes.
fn arguments(text: &str, at: usize) -> Vec<String> {
    let (mut out, mut current, mut depth, mut quoted) = (Vec::new(), String::new(), 0, false);
    let mut chars = text[at..].chars();
    while let Some(c) = chars.next() {
        if quoted {
            current.push(c);
            if c == '\\' {
                current.extend(chars.next());
            } else if c == '"' {
                quoted = false;
            }
        } else if c == '"' {
            quoted = true;
            current.push(c);
        } else if matches!(c, '(' | '[' | '{') {
            depth += 1;
            current.push(c);
        } else if matches!(c, ')' | ']' | '}') {
            if depth == 0 {
                break;
            }
            depth -= 1;
            current.push(c);
        } else if c == ',' && depth == 0 {
            out.push(std::mem::take(&mut current));
        } else if c.is_whitespace() {
            if !current.is_empty() && !current.ends_with(' ') {
                current.push(' ');
            }
        } else {
            current.push(c);
        }
    }
    out.push(current);
    out.into_iter().map(|a| a.trim().to_owned()).collect()
}

/// The part of a source file before its own test module.
fn without_tests(text: &str) -> &str {
    let mut from = 0;
    while let Some(found) = text[from..].find("#[cfg(test)]") {
        let at = from + found;
        let after = text[at + "#[cfg(test)]".len()..].trim_start();
        let after = after.strip_prefix("pub(crate) ").or_else(|| after.strip_prefix("pub ")).unwrap_or(after);
        let opens = after.find('{').is_some_and(|open| after.find(';').is_none_or(|end| open < end));
        if after.starts_with("mod ") && opens {
            return &text[..at];
        }
        from = at + 1;
    }
    text
}

/// Every window, box and desktop window built in the files under `dir`:
/// the file, and the title or identity it is given, as written.
fn built(dir: &Path, under: &str, out: &mut BTreeSet<(String, String)>) {
    // How a window is built, and which argument names it.
    const CALLS: [(&str, usize, &str); 5] = [
        ("dialog::window(", 1, ""),
        ("Window::new(", 0, ""),
        ("dialog::modal(", 1, ""),
        ("Modal::new(", 0, ""),
        ("show_native(", 1, "native window: "),
    ];
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let file = format!("{under}{name}");
        if path.is_dir() {
            if name != "tests" && !["flow_tests", "open_bench"].contains(&file.as_str()) {
                built(&path, &format!("{file}/"), out);
            }
            continue;
        }
        let test_file = name == "tests.rs" || name.ends_with("_tests.rs") || file.starts_with("open_bench");
        if !name.ends_with(".rs") || test_file {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let text = without_tests(&text);
        for (call, argument, prefix) in CALLS {
            for (at, _) in text.match_indices(call) {
                // `MapWindow::new(` is not a window on the screen, and `fn show_native(` is not a call.
                let before = &text[..at];
                if before.ends_with(|c: char| c.is_alphanumeric() || c == '_') || before.ends_with("fn ") {
                    continue;
                }
                if let Some(written) = arguments(text, at + call.len()).get(argument) {
                    out.insert((file.clone(), format!("{prefix}{written}")));
                }
            }
        }
    }
}

#[test]
fn every_window_has_a_help_page_or_says_it_has_none() {
    let mut found = BTreeSet::new();
    built(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), "", &mut found);
    let listed: BTreeSet<(String, String)> = WINDOWS.iter().map(|(file, written, _)| (file.to_string(), written.to_string())).collect();
    assert_eq!(listed.len(), WINDOWS.len(), "a window is listed twice in WINDOWS");
    let missing: Vec<_> = found.difference(&listed).collect();
    assert!(missing.is_empty(), "give each of these windows a row in WINDOWS (help/context.rs), with its page or None: {missing:#?}");
    let gone: Vec<_> = listed.difference(&found).collect();
    assert!(gone.is_empty(), "these rows of WINDOWS are for windows that are no longer built: {gone:#?}");
    // One title, one page: F1 knows a window by its title alone.
    for (_, written, page) in WINDOWS {
        if let Some(title) = context::plain_title(written) {
            let same = WINDOWS.iter().filter(|(_, other, _)| context::plain_title(other) == Some(title));
            assert!(same.clone().all(|(_, _, other)| other == page), "two windows are called {title} and have different pages");
        }
    }
    // F1 finds an open window by the identity egui gives its title.
    let mut h = Harness::builder().with_size([900.0, 600.0]).build_ui(|ui| {
        le_ui::dialog::window(ui.ctx(), "Find").show(ui.ctx(), |ui| {
            ui.label("A window as the program builds one");
        });
    });
    h.run();
    assert!(matches!(context::front(&h.ctx), Front::Window(PageId::Search)));
}
