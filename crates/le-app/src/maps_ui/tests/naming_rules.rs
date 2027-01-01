//! Making a rule from a map, naming potential maps with it, and undoing that.
use super::*;
use egui_kittest::kittest::NodeT;
use le_core::maps::label_store::Labels;

type Ui = egui_kittest::Harness<'static, State>;

/// "Boost" and a potential twin of it, and a potential map of another size.
fn set_up() -> Ui {
    let mut h = harness_seeded(|bytes| {
        bytes[0x100..0x104].copy_from_slice(&[10, 20, 30, 40]);
        bytes[0x200..0x204].copy_from_slice(&[11, 21, 31, 39]);
    });
    let s = h.state_mut();
    s.maps.set_label_file(s.dir.join("map-labels.json"));
    let element = element_of(&s.project);
    let mut pack = Pack::new("Set", Origin::User);
    let mut source = MapDef::new("Boost", &element, 0x100, 4, 1, DataMode::U8);
    (source.factor, source.unit) = (0.5, "Nm".into());
    let mut twin = MapDef::new("Map at 200", &element, 0x200, 4, 1, DataMode::U8);
    twin.potential = true;
    let mut other = MapDef::new("Map at 300", &element, 0x300, 2, 1, DataMode::U8);
    other.potential = true;
    pack.maps = vec![source, twin, other];
    s.project.save_pack(pack).unwrap();
    h.run();
    h
}

fn pack(h: &Ui) -> Pack {
    h.state().project.pack_list().next().unwrap().0.clone()
}

fn click(h: &mut Ui, label: &str) {
    h.get_by_label(label).click();
    h.run();
}

fn saved(h: &Ui) -> Labels {
    Labels::read(&h.state().dir.join("map-labels.json")).unwrap()
}

fn make_rule(h: &mut Ui) {
    h.get_by_label("Boost").click_secondary();
    h.run();
    click(h, "Create rule from this map…");
    click(h, "Save rule");
}

#[test]
fn a_rule_from_one_map_names_its_twin_in_one_undo_step() {
    let mut h = set_up();
    make_rule(&mut h);
    let rules = saved(&h).rules;
    assert_eq!((rules.len(), rules[0].name.as_str(), rules[0].low, rules[0].high), (1, "Boost", 7.0, 43.0));
    let before = pack(&h);
    h.get_by_label("Map at 200").click();
    h.run();
    h.get_by_label("Map at 300").click_modifiers(egui::Modifiers::CTRL);
    h.run();
    click(&mut h, "Apply naming rules…");
    h.get_by_label("Set · Map at 200 · 200h");
    h.get_by_label("another map already has this name");
    h.get_by_label("1 map fits no rule and is not listed.");
    assert_eq!(pack(&h), before, "a preview changes nothing");
    click(&mut h, "Name 1 map");
    let after = pack(&h);
    let named = &after.maps[1];
    assert_eq!((named.name.as_str(), named.factor, named.unit.as_str(), named.potential), ("Boost", 0.5, "Nm", true));
    assert_eq!(named.comment, "Named by rule “Boost”.");
    assert_eq!((&after.maps[0], &after.maps[2]), (&before.maps[0], &before.maps[2]));
    let s = h.state_mut();
    assert_eq!(s.maps.undo_steps.len(), 1);
    let (_, changes, _) = s.maps.undo_steps.pop().unwrap();
    assert!(s.maps.put_back(&mut s.project, changes.into_iter().map(|c| (c.pack_id, c.before)).collect(), None));
    assert_eq!(pack(&h), before);
}

#[test]
fn an_unticked_map_is_left_and_two_rules_are_ambiguous() {
    let mut h = set_up();
    make_rule(&mut h);
    h.get_by_label("Map at 200").click_modifiers(egui::Modifiers::CTRL);
    h.run();
    click(&mut h, "Apply naming rules…");
    click(&mut h, "Set · Map at 200 · 200h");
    assert!(h.get_by_label("Name 0 maps").accesskit_node().is_disabled());
    click(&mut h, "Cancel");
    let file = h.state().dir.join("map-labels.json");
    Labels::update(&file, |l| {
        let second = le_core::maps::rules::NamingRule { name: "Second".into(), ..l.rules[0].clone() };
        l.put_rule(None, second)
    })
    .unwrap();
    click(&mut h, "Apply naming rules…");
    h.get_by_label("Ambiguous: fits more than one rule (Boost, Second). Not changed.");
    assert!(h.get_by_label("Name 0 maps").accesskit_node().is_disabled());
}

#[test]
fn a_rule_is_renamed_edited_and_deleted_in_the_list() {
    let mut h = set_up();
    make_rule(&mut h);
    h.get_by_label("Set").click_secondary();
    h.run();
    click(&mut h, "Rules and learned axes");
    click(&mut h, "List of rules…");
    click(&mut h, "Rename");
    h.get_by_label("New name").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run();
    h.get_by_label("New name").type_text("Charge");
    h.run();
    click(&mut h, "Save name");
    assert_eq!((saved(&h).rules[0].name.as_str(), saved(&h).rules[0].map_name.as_str()), ("Charge", "Boost"));
    click(&mut h, "Edit…");
    click(&mut h, "Scaling");
    click(&mut h, "Save rule");
    assert_eq!(saved(&h).rules[0].scaling, None);
    h.get_by_label("Saved “Charge”.");
    click(&mut h, "Delete");
    assert_eq!(saved(&h).rules.len(), 1, "asks first");
    click(&mut h, "Delete this rule");
    assert!(saved(&h).rules.is_empty());
}

#[test]
fn a_damaged_rules_file_is_reported_and_kept() {
    let mut h = set_up();
    let file = h.state().dir.join("map-labels.json");
    std::fs::write(&file, "{").unwrap();
    h.get_by_label("Boost").click_secondary();
    h.run();
    click(&mut h, "Create rule from this map…");
    click(&mut h, "Save rule");
    h.get_by_label_contains("It has been left as it is.");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{");
}

#[test]
fn an_axis_learned_in_the_project_describes_another_map_in_one_undo_step() {
    let mut h = set_up();
    let mut p = pack(&h);
    for (i, address) in [(0, 0x40), (1, 0x60)] {
        p.maps[i].x_axis.source =
            maps::AxisSource::Memory { address, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    }
    p.maps[0].x_axis.unit = "rpm".into();
    h.state_mut().project.save_pack(p).unwrap();
    // The same breakpoints behind both axes.
    let s = h.state_mut();
    let mut bytes = s.grid.image.data().to_vec();
    bytes.copy_within(0x40..0x44, 0x60);
    s.grid = HexGrid::new(Image::new(bytes));
    h.run();
    let menu = |h: &mut Ui, entry: &str| {
        h.get_by_label("Set").click_secondary();
        h.run();
        click(h, "Rules and learned axes");
        click(h, entry);
    };
    menu(&mut h, "Learn axes from this project");
    h.get_by_label("Learned 1 new axis description; 0 already known.");
    let before = pack(&h);
    menu(&mut h, "Apply learned axes…");
    h.get_by_label("Set · Map at 200 · 200h · X axis");
    click(&mut h, "Describe 1 axis");
    assert_eq!(pack(&h).maps[1].x_axis.unit, "rpm");
    let s = h.state_mut();
    assert_eq!(s.maps.undo_steps.len(), 1);
    let (_, changes, _) = s.maps.undo_steps.pop().unwrap();
    assert!(s.maps.put_back(&mut s.project, changes.into_iter().map(|c| (c.pack_id, c.before)).collect(), None));
    assert_eq!(pack(&h), before);
}
