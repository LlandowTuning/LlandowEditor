//! The file name of an export, made from a template. A batch export names
//! each of its files with it (`browser/library/batch.rs`). A single export
//! suggests it in the save dialog, from the template in the settings, which
//! is set in Preferences > General.

use eframe::egui;
use le_core::ltdef::file_stem;
use le_core::project::Project;

/// The single export's template until the user sets another. It gives the
/// name the editor suggested before there was a template: the project, the
/// version, and the memory when the project has several.
pub(crate) const DEFAULT: &str = "{project} - {version} - {element}";

/// What stands between two parts of a name, and goes with a part that is left out.
const SEPARATORS: [char; 5] = [' ', '-', '_', '.', ','];

/// What the placeholders stand for in one export. A part that is `None` is
/// left out of the name together with the separator in front of it.
pub(crate) struct Parts<'a> {
    pub project: &'a str,
    pub version: Option<&'a str>,
    /// The memory's name.
    pub element: Option<&'a str>,
    /// The saved version's ID.
    pub id: &'a str,
    /// The image's SHA-256 in hex. The name takes the first 12 characters.
    pub hash: &'a str,
    /// The file's place in a batch export, from 1.
    pub n: usize,
}

/// The file name `template` gives for `parts`, ending in `.bin`. Each part
/// and the whole name are made safe for every file system
/// ([`le_core::ltdef::file_stem`]).
pub(crate) fn file_name(template: &str, parts: &Parts) -> Result<String, String> {
    let template = template.trim();
    if template.is_empty() || template.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || template.contains("..") {
        return Err("Choose a filename template without folders or reserved characters.".into());
    }
    let unknown = || "Unknown placeholder. Use {project}, {version}, {element}, {id}, {hash} or {n}.".to_string();
    let mut name = String::new();
    // Where the last part ends: a part that is left out takes the separator in
    // front of it, never the end of the part before.
    let mut floor = 0;
    // Nothing is in front of a part that was left out: the separator behind it goes instead.
    let mut skip = false;
    let mut left_out = false;
    let mut rest = template;
    while let Some(at) = rest.find(['{', '}']) {
        let (text, from) = rest.split_at(at);
        let (token, after) = from.split_at(from.find('}').ok_or_else(unknown)? + 1);
        name.push_str(if skip { text.trim_start_matches(SEPARATORS) } else { text });
        let value = match token {
            "{project}" => Some(file_stem(parts.project)),
            "{version}" => parts.version.map(file_stem),
            "{element}" => parts.element.map(file_stem),
            "{id}" => Some(file_stem(parts.id)),
            "{hash}" => Some(file_stem(&parts.hash.chars().take(12).collect::<String>())),
            "{n}" => Some(format!("{:04}", parts.n)),
            _ => return Err(unknown()),
        };
        match value {
            Some(value) => {
                name.push_str(&value);
                floor = name.len();
                skip = false;
            }
            None => {
                name.truncate(floor + name[floor..].trim_end_matches(SEPARATORS).len());
                skip = name.is_empty();
                left_out = true;
            }
        }
        rest = after;
    }
    name.push_str(if skip { rest.trim_start_matches(SEPARATORS) } else { rest });
    let name = name.trim_end_matches(".bin").trim();
    if left_out && name.is_empty() {
        return Err(
            "{element} is left out when a project has one memory, and nothing else is in this name. Add {project} or {version}.".into()
        );
    }
    Ok(format!("{}.bin", file_stem(name)))
}

/// The name a single export of the working copy suggests. `{element}` is the
/// memory's name when the project has several, as before there was a
/// template. `{hash}` is of `image`, the bytes that are exported. A template
/// that cannot be used gives the standard name: Preferences says why.
pub(crate) fn for_working_copy(template: &str, project: &Project, image: &[u8]) -> String {
    let id = &project.versions().working_base_version_id;
    // Hashing reads the whole image: only for a template that asks for it.
    let hash = if template.contains("{hash}") { le_core::project::fsio::sha256_hex(image) } else { String::new() };
    let parts = Parts {
        project: &project.manifest().name,
        version: project.version(id).map(|v| v.name.as_str()).filter(|name| !name.trim().is_empty()),
        element: (project.element_count() > 1).then(|| project.active_element().name.as_str()),
        id,
        hash: &hash,
        n: 1,
    };
    file_name(template, &parts)
        .or_else(|_| file_name(DEFAULT, &parts))
        .unwrap_or_else(|_| format!("{}.bin", file_stem(&project.manifest().name)))
}

/// What `template` gives for a made-up project with one memory, and for the
/// same project with several. An error when a single export cannot use it.
pub(crate) fn examples(template: &str) -> Result<(String, String), String> {
    let one = Parts {
        project: "Golf GTI",
        version: Some("Stage 1"),
        element: None,
        id: "5f0c2a9e41d74b6c8a3e9d1f7b204c6a",
        hash: "3fa9c2d41b7e58a06c1d9e2f4b7a8c3d5e6f708192a3b4c5d6e7f8091a2b3c4d",
        n: 1,
    };
    let several = Parts { element: Some("EEPROM"), ..one };
    Ok((file_name(template, &one)?, file_name(template, &several)?))
}

/// The template in Preferences, with what it gives. True when it changed.
pub(crate) fn preference(ui: &mut egui::Ui, template: &mut String) -> bool {
    le_ui::dialog::heading(ui, "Export file name");
    let mut changed = false;
    ui.horizontal(|ui| {
        let label = ui.label("Template");
        changed |= ui.add(egui::TextEdit::singleline(template).desired_width(300.)).labelled_by(label.id).changed();
        if ui
            .add_enabled(template.as_str() != DEFAULT, egui::Button::new("Standard name"))
            .on_hover_text(format!("Back to {DEFAULT}"))
            .clicked()
        {
            *template = DEFAULT.into();
            changed = true;
        }
    });
    match examples(template) {
        Ok((one, several)) => {
            ui.label(format!("Example: {one}"));
            if several != one {
                ui.label(format!("In a project with several memories: {several}"));
            }
        }
        Err(why) => {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("{why} Until this is corrected, Export file suggests the standard name."),
            );
        }
    }
    ui.weak(
        "Export file suggests this name for the working copy, and you can still type another one there. The placeholders are those \
         of a batch export: {project}, {version}, {element} (the memory, left out when the project has only one), {hash} (the \
         first 12 characters of the image's SHA-256), {id} (the saved version's ID) and {n} (0001 for a single file).",
    );
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name the editor suggested before there was a template.
    fn before(project: &Project) -> String {
        let name = match project.version(&project.versions().working_base_version_id) {
            Some(v) => format!("{} - {}", project.manifest().name, v.name),
            None => project.manifest().name.clone(),
        };
        let name = if project.element_count() > 1 { format!("{name} - {}", project.active_element().name) } else { name };
        format!("{}.bin", file_stem(&name))
    }

    #[test]
    fn the_standard_template_gives_the_name_suggested_before_with_one_memory_and_with_several() {
        let dir = tempfile::tempdir().unwrap();
        let one = Project::create(&dir.path().join("one.ltproj"), "Golf 2.0 TDI (CR)", vec![0; 16]).unwrap();
        assert_eq!(for_working_copy(DEFAULT, &one, &[0; 16]), before(&one));
        assert_eq!(for_working_copy(DEFAULT, &one, &[0; 16]), "Golf 2_0 TDI _CR_ - Original.bin");

        let mut two = crate::maps_ui::two_elements(&dir.path().join("two.ltproj"), &[1; 16]);
        assert_eq!(for_working_copy(DEFAULT, &two, &[1; 16]), before(&two));
        assert!(two.set_active_index(1));
        assert_eq!(for_working_copy(DEFAULT, &two, &[1; 16]), before(&two));
        assert_eq!(for_working_copy(DEFAULT, &two, &[1; 16]), "Two memories - Original - EEPROM.bin");
    }

    #[test]
    fn a_template_fills_every_placeholder_and_leaves_out_a_missing_memory_with_its_separator() {
        let (one, several) = examples("{n}_{element}_{project} {version} {hash} {id}.bin").unwrap();
        assert_eq!(one, "0001_Golf GTI Stage 1 3fa9c2d41b7e 5f0c2a9e41d74b6c8a3e9d1f7b204c6a.bin");
        assert_eq!(several, "0001_EEPROM_Golf GTI Stage 1 3fa9c2d41b7e 5f0c2a9e41d74b6c8a3e9d1f7b204c6a.bin");
        assert_eq!(examples("{element} - {project}").unwrap().0, "Golf GTI.bin");
        assert_eq!(examples("{project} - {element} - {version}").unwrap().0, "Golf GTI - Stage 1.bin");
        // The hash is of the bytes that are exported, and only the template's own text is cleaned.
        let dir = tempfile::tempdir().unwrap();
        let p = Project::create(&dir.path().join("p.ltproj"), "A", vec![7; 8]).unwrap();
        let hash = le_core::project::fsio::sha256_hex(&[7; 8]);
        assert_eq!(for_working_copy("{project}+{hash}", &p, &[7; 8]), format!("A_{}.bin", &hash[..12]));
    }

    #[test]
    fn a_template_that_cannot_be_used_is_refused_with_a_message_and_export_suggests_the_standard_name() {
        let unknown = "Unknown placeholder. Use {project}, {version}, {element}, {id}, {hash} or {n}.";
        for template in ["{project} - {date}", "{project", "project}", "{Project}", "{}"] {
            assert_eq!(examples(template).unwrap_err(), unknown, "{template}");
        }
        let reserved = "Choose a filename template without folders or reserved characters.";
        for template in ["", "  ", "..\\{project}", "exports/{project}", "{project}: {version}", "{project}?"] {
            assert_eq!(examples(template).unwrap_err(), reserved, "{template}");
        }
        assert!(examples("{element}").unwrap_err().contains("Add {project} or {version}."));

        let dir = tempfile::tempdir().unwrap();
        let p = Project::create(&dir.path().join("p.ltproj"), "A", vec![0; 8]).unwrap();
        for template in ["{project} - {date}", "", "{element}"] {
            assert_eq!(for_working_copy(template, &p, &[0; 8]), "A - Original.bin", "{template}");
        }
    }
}
