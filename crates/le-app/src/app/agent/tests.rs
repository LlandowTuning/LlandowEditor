use super::*;
mod real;
use crate::tests::{PATIENCE, settled};
use egui_kittest::{Harness, kittest::Queryable};
use le_core::{
    DataMode,
    maps::{MapDef, Origin, Pack},
};

fn fixture(dir: &tempfile::TempDir) -> EditorWindow {
    let mut editor = crate::tests::app(&egui::Context::default());
    let mut project = Project::create(&dir.path().join("Example.ltproj"), "Example", vec![0; 4096]).unwrap();
    let element = project.manifest().elements[0].element_id.clone();
    let mut pack = Pack::new("Examples", Origin::User);
    pack.maps.push(MapDef::new("Example table", &element, 128, 4, 2, DataMode::U8));
    project.save_pack(pack).unwrap();
    let mut hidden = Pack::new("Disabled", Origin::Imported);
    hidden.maps.push(MapDef::new("Hidden", &element, 200, 2, 2, DataMode::U8));
    let id = hidden.pack_id.clone();
    project.save_pack(hidden).unwrap();
    project.set_pack_enabled(&id, false).unwrap();
    project.set_property(keys::ECU_MODEL, "Demo").unwrap();
    project.set_property(keys::VIN, "Private").unwrap();
    editor.project = Some(project);
    editor
}

fn run(editor: &mut EditorWindow, tool: &str, args: Value) -> Result<Value, String> {
    editor.tools.agent.link.as_mut().unwrap().run(editor.project.as_mut().unwrap(), &mut editor.grid, &mut editor.maps, tool, &args)
}

fn preview(editor: &mut EditorWindow) -> Result<Value, String> {
    let context = run(editor, "context", json!({}))?;
    run(
        editor,
        "preview",
        json!({"context":context["context"],"map":"m1","steps":[{"op":"set","cell":[0,0],"value":"10"},{"op":"add","cell":[1,3],"value":"20"}]}),
    )
}

fn request(h: &mut Harness<'_, EditorWindow>, name: &str, args: Value) -> Value {
    request_from(h, |editor| editor, name, args)
}

/// Exercise the same listener, wake-up and viewport queue as a real client.
fn request_from<T>(h: &mut Harness<'_, T>, editor: impl FnOnce(&mut T) -> &mut EditorWindow, name: &str, args: Value) -> Value {
    use std::time::{Duration, Instant};
    let server = &editor(h.state_mut()).tools.agent.link.as_ref().unwrap().server;
    let url = format!("http://127.0.0.1:{}/mcp", server.port());
    let auth = format!("Bearer {}", server.token());
    let data = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}});
    let worker = std::thread::spawn(move || {
        let client = ureq::AgentBuilder::new().redirects(0).try_proxy_from_env(false).timeout(PATIENCE).build();
        let response =
            client.post(&url).set("Content-Type", "application/json").set("Authorization", &auth).send_string(&data.to_string()).unwrap();
        serde_json::from_reader::<_, Value>(response.into_reader()).unwrap()
    });
    let start = Instant::now();
    while !worker.is_finished() {
        // A little longer than the client, so its own error is the one shown.
        assert!(start.elapsed() < PATIENCE + Duration::from_secs(10));
        h.step();
        std::thread::sleep(Duration::from_millis(2));
    }
    let reply = worker.join().unwrap();
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    reply["result"]["structuredContent"].clone()
}

#[test]
fn cli_project_stays_in_open_projects_and_reuses_its_mcp_editor() {
    use crate::{ProjectTarget, Screen, app::startup::session_start, windows::Windows, workspace::Page};
    use le_core::project::VersionProps;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Example.ltproj");
    let mut project = fixture(&dir).project.unwrap();
    let base = project.versions().original_version_id.clone();
    let version = project.import_version(&base, 0, vec![3; 4096], VersionProps::named("Stage 1")).unwrap();
    project.switch_working_copy(&version).unwrap();
    project.close();
    let other = dir.path().join("Other.ltproj");
    Project::create(&other, "Other", vec![9; 4096]).unwrap().close();

    let mut first = crate::tests::app(&egui::Context::default());
    first.screen = Screen::Start;
    let args = crate::parse_args([root.to_string_lossy().into_owned()], &[]).unwrap();
    let crate::app::launch::Request::Projects(paths) = crate::app::launch::Request::from_args(&args).unwrap() else {
        panic!("expected a project launch")
    };
    let target = ProjectTarget::Open(paths[0].clone());
    first.session.pending_project = session_start(&first.settings, Some(target), false).0;
    let mut h = Harness::builder()
        .with_size([1500., 1000.])
        .with_max_steps(40)
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, w: &mut Windows| w.frame(ui, None), Windows::with_workspace(first));
    h.run();
    h.run();
    let rows = &h.state().first.workspace.editors;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].root, root);
    assert_eq!(rows[0].version_id, version);
    let id = rows[0].id;
    let editor = h.state_mut().active_editor_for_test();
    assert_eq!(editor.session.document.as_ref().unwrap().id, id);
    editor.tools.agent.open = true;
    h.run();
    h.get_by_label("Start read-only").click();
    h.run();
    let context = request_from(&mut h, Windows::active_editor_for_test, "context", json!({}));
    assert_eq!(context["project"], "Example");
    assert_eq!(context["version"], version);
    assert_eq!(context["writable"], false);
    let editor = h.state_mut().active_editor_for_test();
    let port = editor.tools.agent.link.as_ref().unwrap().server.port();
    editor.tools.agent.open = false;
    h.state_mut().first.workspace.page = Page::OpenProjects;
    h.run();
    h.get_by_label("Stage 1");
    h.get_by_role_and_label(egui::Role::Button, "Show its window");
    h.get_by_role_and_label(egui::Role::Button, "By window");

    // A second open request must refocus the shared document,
    // even if a different editor has since taken focus.
    let ctx = h.ctx.clone();
    assert_ne!(h.state_mut().open_window(&ctx, Some(other)), id);
    h.run();
    assert_ne!(h.state_mut().active_editor_for_test().session.document.as_ref().unwrap().id, id);
    h.state_mut().first.session.pending_project = Some(ProjectTarget::Open(root.join(".")));
    h.run();
    h.run();
    assert_eq!(h.state().count(), 3);
    assert_eq!(h.state().first.workspace.editors.len(), 2);
    assert_eq!(h.state().first.workspace.open_list.as_ref().unwrap().entries().len(), 2);
    h.state_mut().first.workspace.manage_windows = true;
    h.run();
    assert_eq!(h.get_all_by_role_and_label(egui::Role::Button, "Show").count(), 2);
    let editor = h.state_mut().active_editor_for_test();
    assert_eq!(editor.session.document.as_ref().unwrap().id, id);
    assert_eq!(editor.tools.agent.link.as_ref().unwrap().server.port(), port);
    let again = request_from(&mut h, Windows::active_editor_for_test, "context", json!({}));
    assert_eq!(again["version"], version);
    assert_eq!(again["context"], context["context"]);
}

#[test]
fn agent_review_is_local_then_one_verified_journal_edit_and_one_undo() {
    let dir = tempfile::tempdir().unwrap();
    let mut editor = fixture(&dir);
    assert!(editor.tools.agent.link.is_none());
    let ctx = editor.ctx.clone();
    editor.run(&ctx, crate::chrome::Cmd::Agent);
    let mut h = crate::test_harness()
        .with_size([1200., 900.])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, editor: &mut EditorWindow| editor.frame(ui, None), editor);
    settled(&mut h);
    h.get_by_label("Start read-only").click();
    settled(&mut h);
    let context = request(&mut h, "context", json!({}));
    assert_eq!(context["mapCount"], 1);
    assert_eq!(context["selection"]["ecuModel"], "Demo");
    assert!(!context.to_string().contains("Private"));
    assert_eq!(context["writable"], false);
    assert!(preview(h.state_mut()).is_err());
    h.get_by_label("Allow reviewed edits").click();
    settled(&mut h);
    h.state_mut().tools.agent.open = false;
    let context = request(&mut h, "context", json!({}));
    let draft = request(
        &mut h,
        "preview",
        json!({"context":context["context"],"map":"m1","steps":[{"op":"set","cell":[0,0],"value":"10"},{"op":"add","cell":[1,3],"value":"20"}]}),
    );
    assert!(h.state().tools.agent.open);
    let apply = json!({"token":draft["token"]});
    assert!(run(h.state_mut(), "apply", apply.clone()).is_err());
    assert_eq!(h.state().project.as_ref().unwrap().submitted(), 0);
    settled(&mut h);
    h.get_by_label("Examples    ·    0x80");
    h.get_by_label("Approve preview").scroll_to_me();
    settled(&mut h);
    h.get_by_label("Approve preview").click();
    settled(&mut h);
    h.get_by_label("MCP · approved");
    assert_eq!(h.state().project.as_ref().unwrap().submitted(), 0);
    let result = request(&mut h, "apply", apply.clone());
    assert_eq!(result["sha256"], sha256_hex(h.state().grid.image.data()));
    assert_eq!(result["checksum"], "not checked");
    let readback = request(&mut h, "view", json!({"context":result["context"],"map":"m1","detail":"changed"}));
    assert_eq!(readback["cells"][1]["current"], 20.0);
    let project = h.state().project.as_ref().unwrap();
    assert_eq!(project.working(0).unwrap()[128..136], [10, 0, 0, 0, 0, 0, 0, 20]);
    assert_eq!(project.original(0).unwrap()[128..136], [0; 8]);
    let submitted = project.submitted();
    assert!(submitted > 0);
    assert_eq!(project.acknowledged(), submitted);
    assert_eq!(result["verification"]["journalAcknowledged"], submitted);
    assert_eq!(result["verification"]["workingImageSha256Matches"], true);
    assert_eq!(run(h.state_mut(), "apply", apply).unwrap()["replayed"], true);
    assert_eq!(h.state().project.as_ref().unwrap().submitted(), submitted);
    let a = h.state_mut();
    a.grid.undo();
    assert!(a.pass_edits_to_project());
    assert!(!a.grid.changes.can_undo());
    assert_eq!(a.project.as_ref().unwrap().working(0).unwrap()[128..136], [0; 8]);
    a.grid.redo();
    assert!(a.pass_edits_to_project());
    a.close_project();
    assert!(a.tools.agent.link.is_none());
    let reopened = Project::open(&dir.path().join("Example.ltproj")).unwrap();
    assert_eq!(reopened.working(0).unwrap()[128..136], [10, 0, 0, 0, 0, 0, 0, 20]);
}

#[test]
fn agent_rejects_stale_drafts_and_drops_connection_when_image_reloads() {
    let dir = tempfile::tempdir().unwrap();
    let mut editor = fixture(&dir);
    let project = editor.project.as_ref().unwrap();
    let mut link = Link::start(&editor.ctx, project).unwrap();
    link.allow_edits = true;
    let config: Value = serde_json::from_str(&link.config()).unwrap();
    let config = &config["mcpServers"]["llandoweditor"];
    assert_eq!(config["env"]["LE_MCP_PORT"], link.server.port().to_string());
    assert!(config["env"]["LE_MCP_TOKEN"] == link.server.token());
    editor.tools.agent.link = Some(link);
    let p = project.pack_list().next().unwrap().0;
    editor.maps.open_window(&p.pack_id, &p.maps[0].map_id);
    let context = run(&mut editor, "context", json!({})).unwrap();
    assert_eq!(context["selection"]["handle"], "m1");
    assert_eq!(context["selection"]["rowEnd"], 0);
    let draft = preview(&mut editor).unwrap();
    let link = editor.tools.agent.link.as_mut().unwrap();
    assert!(link.session.approve(draft["token"].as_str().unwrap()));
    editor.grid.type_nibble(1);
    assert!(editor.pass_edits_to_project());
    editor.agent_frame(&editor.ctx.clone());
    assert!(editor.tools.agent.link.as_ref().unwrap().session.review().is_none());
    assert!(run(&mut editor, "apply", json!({"token":draft["token"]})).is_err());
    assert_eq!(editor.grid.image.data()[128], 0);
    editor.reload_image();
    assert!(editor.tools.agent.link.is_none());
}

#[test]
fn wrong_preview_digest_never_enters_the_journal_or_costs_the_redo_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut editor = fixture(&dir);
    editor.grid.type_nibble(1);
    assert!(editor.pass_edits_to_project());
    editor.grid.undo();
    assert!(editor.pass_edits_to_project());
    let project = editor.project.as_mut().unwrap();
    let seq = project.submitted();
    let proposal = Proposal::bytes(&editor.grid.image, 128, &[10], "wrong digest").unwrap();
    assert!(commit(project, &mut editor.grid, &mut editor.maps, proposal, &json!({"sha256":"invalid"})).is_err());
    assert_eq!(seq, project.submitted());
    assert!(editor.grid.changes.can_redo());
    assert!(!editor.grid.changes.can_undo());
    assert_eq!(project.working(0).unwrap(), editor.grid.image.data());
}

#[test]
fn agent_profile_uses_current_anchors_original_and_only_the_selected_map_and_row() {
    let mut image = le_core::Image::with_baseline(vec![0; 6], vec![1, 2, 3, 4, 5, 6]).unwrap();
    image.set_sources(&[0; 6], vec![90; 6], true);
    let map = MapDef::new("Table", "e", 0, 3, 2, DataMode::U8);
    let column = MapDef::new("Column", "e", 0, 1, 6, DataMode::U8);
    let changes = [
        json!({"map":"m1","row":1,"column":1,"before":5,"after":9}),
        json!({"map":"m1","row":0,"column":1,"before":2,"after":10}),
        json!({"map":"m2","row":1,"column":0,"before":2,"after":14}),
    ];
    assert_eq!(review::profile(&map, &image, "m1", &changes, 1).unwrap(), [[0., 4., 4.], [0., 5., 9.], [0., 6., 6.]]);
    assert_eq!(review::profile(&column, &image, "m2", &changes, 1).unwrap()[1], [0., 2., 14.]);
    assert!(review::profile(&map, &le_core::Image::new(vec![0; 6]), "m1", &changes, 1).is_none());
}
