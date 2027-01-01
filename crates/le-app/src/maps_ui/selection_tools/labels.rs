//! Where the commands about naming rules and learned axes are offered, and the
//! per-user file they are kept in.
use super::*;
use naming::{Dialog, Preview, RuleList};
use std::path::PathBuf;

/// A command chosen on a pack.
#[derive(Clone, Copy)]
pub(in crate::maps_ui) enum LabelCommand {
    /// Name the pack's potential maps.
    Name,
    Rules,
    /// Describe the axes of the pack's maps.
    Describe,
    /// Learn from the whole project.
    Learn,
    Learned,
}

const DESCRIBE_TIP: &str = "Describe undescribed axes whose breakpoints were learned from other maps";
const NAME_TIP: &str = "See what the naming rules would call these maps, then apply the names you tick";

/// The entry of a pack's context menu.
pub(in crate::maps_ui) fn pack_menu(ui: &mut Ui, pack: &Pack, editable: bool) -> Option<LabelCommand> {
    let mut command = None;
    ui.menu_button("Rules and learned axes", |ui| {
        let potential = pack.maps.iter().any(|m| m.potential);
        if ui
            .add_enabled(editable && potential, egui::Button::new("Apply naming rules…"))
            .on_hover_text(NAME_TIP)
            .on_disabled_hover_text("This pack has no potential maps that can be changed")
            .clicked()
        {
            command = Some(LabelCommand::Name);
        }
        if ui.button("List of rules…").on_hover_text("Rename, edit, delete, export and import the rules").clicked() {
            command = Some(LabelCommand::Rules);
        }
        ui.separator();
        let tip = "Remember how the confirmed maps of the switched-on packs describe their axes";
        if ui.button("Learn axes from this project").on_hover_text(tip).clicked() {
            command = Some(LabelCommand::Learn);
        }
        if ui.add_enabled(editable, egui::Button::new("Apply learned axes…")).on_hover_text(DESCRIBE_TIP).clicked() {
            command = Some(LabelCommand::Describe);
        }
        if ui.button("List of learned axes…").on_hover_text("See what was learned and delete entries").clicked() {
            command = Some(LabelCommand::Learned);
        }
    });
    command
}

impl Tools {
    /// The naming rules file. Tests must name their own: they never touch the
    /// user's settings folder.
    pub(super) fn label_file(&self) -> Result<PathBuf, String> {
        if let Some(path) = &self.label_file {
            return Ok(path.clone());
        }
        if cfg!(test) {
            return Err("Tests keep their naming rules in a folder of their own.".into());
        }
        let dir = crate::app::settings::config_dir().ok_or("Cannot find the editor settings folder.")?;
        Ok(dir.join("map-labels.json"))
    }

    fn open_labels(&mut self, project: &Project, window: Dialog) {
        self.panel = Some(Panel::Labels(Box::new(window)));
        self.generation = project.pack_generation();
    }

    pub(super) fn label_buttons(&mut self, ui: &mut Ui, project: &Project, keys: Vec<MapIndex>) {
        if ui.button("Apply naming rules…").on_hover_text(NAME_TIP).clicked() {
            let preview = Preview::new(keys.clone(), &self.label_file());
            self.open_labels(project, Dialog::Preview(Box::new(preview)));
        }
        if ui.button("Apply learned axes…").on_hover_text(DESCRIBE_TIP).clicked() {
            let preview = learned::Preview::new(keys, &self.label_file());
            self.open_labels(project, Dialog::Axes(Box::new(preview)));
        }
    }

    pub(super) fn label_map_menu(&mut self, ui: &mut Ui, key: MapIndex, project: &Project) {
        let tip = "A rule that gives maps of this size, range and axis ends this map's name and scaling";
        if ui.button("Create rule from this map…").on_hover_text(tip).clicked() {
            self.open_labels(project, Dialog::Capture(key));
        }
    }

    pub(in crate::maps_ui) fn label_command(&mut self, project: &Project, grid: &HexGrid, pack_id: &str, command: LabelCommand) {
        let keys = |wanted: fn(&MapDef) -> bool| {
            let (pi, (pack, _)) = project.pack_list().enumerate().find(|(_, (p, _))| p.pack_id == pack_id)?;
            Some(pack.maps.iter().enumerate().filter(|(_, m)| wanted(m)).map(|(mi, _)| (pi, mi)).collect::<Vec<_>>())
        };
        match command {
            LabelCommand::Name => {
                let Some(keys) = keys(|m| m.potential) else { return };
                let preview = Preview::new(keys, &self.label_file());
                self.open_labels(project, Dialog::Preview(Box::new(preview)));
            }
            LabelCommand::Rules => {
                let list = RuleList::open(&self.label_file(), String::new());
                self.open_labels(project, Dialog::Rules(list));
            }
            LabelCommand::Describe => {
                let Some(keys) = keys(|_| true) else { return };
                let preview = learned::Preview::new(keys, &self.label_file());
                self.open_labels(project, Dialog::Axes(Box::new(preview)));
            }
            LabelCommand::Learn => self.notice = Some(learned::learn_project(project, grid, &self.label_file())),
            LabelCommand::Learned => {
                let list = learned::List::open(&self.label_file());
                self.open_labels(project, list);
            }
        }
    }
}

#[cfg(test)]
impl MapsUi {
    pub(in crate::maps_ui) fn set_label_file(&mut self, path: PathBuf) {
        self.selection_tools.label_file = Some(path);
    }
}
