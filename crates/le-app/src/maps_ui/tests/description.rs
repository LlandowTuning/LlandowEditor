use super::*;

/// The text the strip shows behind `caption`, if it shows one.
fn shown(h: &egui_kittest::Harness<'static, State>, caption: &str) -> Option<String> {
    h.query_by_role_and_label(egui::Role::MultilineTextInput, caption).and_then(|field| field.value())
}

#[test]
fn the_description_strip_follows_the_map_and_its_switch_is_remembered() {
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut pack = Pack::new("Mine", Origin::User);
    let mut boost = MapDef::new("Boost target", &element, 0x200, 4, 2, DataMode::U8);
    boost.description = "Target boost over engine speed".into();
    let mut lambda = MapDef::new("Lambda", &element, 0x300, 4, 2, DataMode::U8);
    lambda.comment = "Checked on the dyno".into();
    pack.maps = vec![boost.clone(), lambda.clone()];
    let id = pack.pack_id.clone();
    s.project.save_pack(pack.clone()).unwrap();
    s.maps.open_window(&id, &boost.map_id);
    h.run();
    // The open map's description, as a field to select from; it has no comment.
    assert_eq!(shown(&h, "Description").as_deref(), Some("Target boost over engine speed"));
    assert_eq!(shown(&h, "Comment"), None);

    // It follows a change of the description, and a map with no text has no strip.
    pack.maps[0].description = "Wastegate duty limit".into();
    h.state_mut().project.save_pack(pack.clone()).unwrap();
    h.run();
    assert_eq!(shown(&h, "Description").as_deref(), Some("Wastegate duty limit"));
    pack.maps[0].description = "  ".into();
    h.state_mut().project.save_pack(pack.clone()).unwrap();
    h.run();
    assert_eq!(shown(&h, "Description"), None);
    assert!(h.query_by_label("Edit…").is_none(), "nothing to show takes no room");
    pack.maps[0].description = "Wastegate duty limit".into();
    h.state_mut().project.save_pack(pack.clone()).unwrap();
    h.run();

    // "Edit…" opens the map's properties, where the description is written.
    h.get_by_label("Edit…").click();
    h.run();
    h.run();
    let form = h.state_mut().maps.form.take().expect("the properties opened");
    assert_eq!((form.editing.as_deref(), form.tab), (Some(boost.map_id.as_str()), props::Tab::Map));

    // Switched off in the header, it stays off in the next window opened.
    h.get_by_role_and_label(egui::Role::CheckBox, "Description").click();
    h.run();
    h.run();
    assert_eq!(shown(&h, "Description"), None);
    h.state_mut().maps.open_window(&id, &lambda.map_id);
    h.run();
    assert_eq!(shown(&h, "Comment"), None, "the switch is remembered");

    // Switched on again in that window: a comment alone shows, and its
    // "Edit…" opens the properties on the Comment tab.
    let s = h.state_mut();
    s.maps.windows.retain(|w| w.map_id == lambda.map_id);
    s.maps.windows[0].description.hidden = false;
    h.run();
    assert_eq!(shown(&h, "Comment").as_deref(), Some("Checked on the dyno"));
    h.get_by_label("Edit…").click();
    h.run();
    h.run();
    let form = h.state().maps.form.as_ref().expect("the properties opened");
    assert_eq!((form.editing.as_deref(), form.tab), (Some(lambda.map_id.as_str()), props::Tab::Comment));
}

/// Draws the map window with its description strip to PNGs in `LT_RENDER_DIR`.
#[cfg(feature = "render-tests")]
#[test]
fn render_the_description_strip() {
    let Some(out) = std::env::var_os("LT_RENDER_DIR").map(std::path::PathBuf::from) else { return };
    let mut h = harness();
    let s = h.state_mut();
    let element = element_of(&s.project);
    let mut pack = Pack::new("Mine", Origin::User);
    let mut table = MapDef::new("Boost target", &element, 0x200, 12, 8, DataMode::U8);
    table.description = "Target boost pressure over engine speed and requested torque, before the altitude correction".into();
    table.comment = "Stage 1: raised 6 % above 3000 rpm.\nChecked on the dyno on 12 March; the turbo holds it to 5500 rpm, \
                     above that the wastegate duty map limits it first, so the last two columns were left as they were.\n\
                     Third line.\nFourth line.\nFifth line, which is out of sight until the strip is scrolled."
        .into();
    let mut value = MapDef::new("Idle speed", &element, 0x300, 1, 1, DataMode::U8);
    value.description = "Target idle speed when warm".into();
    pack.maps = vec![table.clone(), value.clone()];
    let id = pack.pack_id.clone();
    s.project.save_pack(pack).unwrap();
    s.maps.open_window(&id, &table.map_id);
    h.run();
    h.run();
    h.render().unwrap().save(out.join("description-table.png")).unwrap();
    let s = h.state_mut();
    s.maps.windows.clear();
    s.maps.open_window(&id, &value.map_id);
    h.run();
    h.run();
    h.render().unwrap().save(out.join("description-value.png")).unwrap();
    let s = h.state_mut();
    let reader = Project::open_read_only(s.project.root()).unwrap();
    std::mem::replace(&mut s.project, reader).close();
    h.run();
    h.run();
    h.render().unwrap().save(out.join("description-read-only.png")).unwrap();
}
