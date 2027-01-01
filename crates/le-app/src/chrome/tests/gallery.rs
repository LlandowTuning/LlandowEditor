use super::*;
use crate::services::plugins::{CommandKey, Indicator, PluginKey, PluginTile, ToolRibbon};

fn sample() -> Gallery {
    let names = ["extension Example", "Byte tools", "Find 0xFF runs", "Map percentage", "Additive checksum", "Hexdump importer"];
    let items: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| PluginTile {
            key: if i == 0 { PluginKey::Connection("example-account") } else { PluginKey::Module(format!("{i}.ltplugin").into()) },
            name: name.to_string(),
            version: "1.0.0".into(),
            publisher: String::new(),
            status: if i == 0 {
                "Sign in required"
            } else if i == 3 {
                "Disabled"
            } else {
                "Ready"
            },
            mark: [icon::CHIP, icon::CHART, icon::FIND, icon::EDIT, icon::CALC, icon::IMPORT][i],
            indicator: if i == 0 || i == 3 { Indicator::Attention } else { Indicator::Good },
        })
        .collect();
    let button =
        |id: &str, label: &str, icon: &str| le_ext::RibbonButton { command: id.into(), label: Some(label.into()), icon: Some(icon.into()) };
    let first = ToolRibbon {
        id: "byte-tools".into(),
        key: items[1].key.clone(),
        name: items[1].name.clone(),
        hash: "123".into(),
        granted: true,
        ribbon: le_ext::Ribbon {
            title: "Byte tools".into(),
            groups: vec![
                le_ext::RibbonGroup {
                    title: "Frequency".into(),
                    commands: vec![button("count-zeros", "Count zeros", "calculator"), button("common-bytes", "Common bytes", "chart")],
                },
                le_ext::RibbonGroup { title: "Patterns".into(), commands: vec![button("longest-run", "Longest run", "find")] },
            ],
        },
    };
    let second = ToolRibbon {
        id: "map-percent".into(),
        key: items[3].key.clone(),
        name: items[3].name.clone(),
        hash: "456".into(),
        granted: false,
        ribbon: le_ext::Ribbon {
            title: "Map tools".into(),
            groups: vec![le_ext::RibbonGroup {
                title: "Adjustments".into(),
                commands: vec![button("add", "Add percentage", "calculator")],
            }],
        },
    };
    Gallery { items, has_tools: true, tools: vec![first, second] }
}

#[test]
fn installed_gallery_pages_and_opens_exactly_the_selected_plugin() {
    let mut h = harness(true);
    h.state_mut().chrome.tab = Tab::Plugins;
    h.run();
    assert!(h.query_by_label("Plugin tools").is_none());
    h.state_mut().gallery = sample();
    h.run();
    h.get_by_label("extension Example").click();
    h.run();
    h.get_by_label("Next plugins").click();
    h.run();
    h.get_by_label("Hexdump importer").click();
    h.run();
    assert_eq!(
        &h.state().cmds,
        &[Cmd::ShowPlugin(PluginKey::Connection("example-account")), Cmd::ShowPlugin(PluginKey::Module("5.ltplugin".into())),]
    );
    h.get_by_label("Previous plugins").click();
    h.run();
    h.get_by_label("extension Example");
}

#[test]
fn switching_ribbons_and_losing_the_last_provider() {
    let mut h = harness(true);
    h.state_mut().gallery = sample();
    h.run();
    h.get_by_label("Plugin tools").click();
    h.run();
    h.get_by_label("Common bytes").click();
    h.run();
    assert_eq!(
        &h.state().cmds,
        &[Cmd::PluginTool(CommandKey { id: "byte-tools".into(), hash: "123".into(), command: "common-bytes".into() })]
    );
    h.get_by_label("Plugin ribbon").click();
    h.run();
    h.get_by_label_contains("Map tools").click();
    h.run();
    h.get_by_label("Add percentage");
    h.get_by_label("Set up");
    assert!(h.query_by_label("Common bytes").is_none());
    h.state_mut().gallery = Gallery::default();
    h.run();
    assert_eq!(h.state().chrome.tab, Tab::Plugins);
    h.get_by_label("Manage plugins");
}

#[cfg(feature = "render-tests")]
#[test]
fn render_plugin_ribbons() {
    let Some(dir) = std::env::var_os("LT_RENDER_DIR") else { return };
    let mut h = harness(true);
    h.state_mut().gallery = sample();
    h.set_size(egui::vec2(1280., 208.));
    for (tab, file) in [(Tab::Plugins, "gallery"), (Tab::PluginTools, "tools")] {
        h.state_mut().chrome.tab = tab;
        h.run();
        h.render().unwrap().save(std::path::PathBuf::from(&dir).join(format!("plugin-{file}.png"))).unwrap();
    }
}
