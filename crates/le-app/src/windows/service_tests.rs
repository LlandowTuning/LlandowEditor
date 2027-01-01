//! Real desktop frames with an in-process identifier. No live account or user files.
use super::*;
use crate::services::extensions::{
    Guarded,
    tests::{TempDir, TestAccount},
};
use egui_kittest::Harness;
use le_services::{ProviderState, testing::FakeServices};
use std::sync::{Arc, Mutex};

#[test]
fn a_secondary_window_uses_the_existing_account_and_receives_its_own_identification() {
    let dir = TempDir::new("shared-account");
    let root = dir.0.join("second.ltproj");
    drop(Project::create(&root, "Second", vec![1; 4096]).unwrap());
    let (fake, services) = FakeServices::new().shared();
    let account = TestAccount { state: Arc::new(Mutex::new(ProviderState::Ready)), services };
    let app = crate::tests::app(&egui::Context::default());
    app.application.attach(Guarded::new(Box::new(account)), &app.ctx);
    let mut h = desktop(app);
    let ctx = h.ctx.clone();
    let id = h.state_mut().open_window(&ctx, Some(root));
    h.step();
    assert!(h.state_mut().app(id).unwrap().online(), "the secondary must see the account");
    until(&mut h, |w| w.app(id).unwrap().project.as_ref().is_some_and(|p| p.identity().is_some()));
    assert!(h.state().first.project.is_none());
    assert_eq!(fake.count("identify "), 1);
}

fn desktop(app: EditorWindow) -> Harness<'static, Windows> {
    crate::test_harness()
        .with_size([1400., 900.])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, w: &mut Windows| w.frame(ui, None), Windows::new(app))
}

fn until(h: &mut Harness<'static, Windows>, mut condition: impl FnMut(&mut Windows) -> bool) {
    // Wall-clock budget, generous for a loaded machine; a genuine hang still fails.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        h.step();
        if condition(h.state_mut()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("identification did not settle: {:?}", h.state().application.queue().entries());
}

#[test]
fn a_version_imported_offline_in_another_window_survives_close_and_goes_to_the_new_writer() {
    use le_core::project::VersionProps;
    use le_services::queue::Queue;
    let dir = TempDir::new("offline-import");
    let root = dir.0.join("history.ltproj");
    let file = dir.0.join("pending.json");
    let mut project = Project::create(&root, "History", vec![1; 4096]).unwrap();
    project.set_identity(serde_json::json!({"status":"unknown"})).unwrap();
    let base = project.root_version_id().to_string();
    let imported = project.import_version(&base, 0, vec![2; 4096], VersionProps::named("Imported")).unwrap();
    drop(project);
    let (fake, services) = FakeServices::new().shared();
    let state = Arc::new(Mutex::new(ProviderState::Unavailable { reason: "Offline".into() }));
    let mut first = crate::tests::app(&egui::Context::default());
    first.application = crate::app::application::Application::new(Some(file.clone()));
    first.application.attach(Guarded::new(Box::new(TestAccount { state: state.clone(), services })), &first.ctx);
    let mut h = desktop(first);
    let ctx = h.ctx.clone();
    let id = h.state_mut().open_window(&ctx, Some(root.clone()));
    h.step();
    h.state_mut().app(id).unwrap().versions.imported = Some(imported.clone());
    h.step();
    assert_eq!(Queue::load(Some(file.clone())).entries().len(), 1);
    assert_eq!(fake.count("identify "), 0);
    h.state_mut().others[0].closing = true;
    h.step();
    assert_eq!(h.state().count(), 1);
    assert!(h.state_mut().first.load_project(ProjectTarget::Open(root)));
    *state.lock().unwrap() = ProviderState::Ready;
    until(&mut h, |w| w.application.queue().entries().is_empty());
    let p = h.state().first.project.as_ref().unwrap();
    assert!(crate::services::ident::version_identity(p, &imported).is_some());
    assert_eq!(fake.count("identify "), 1);
    assert!(Queue::load(Some(file)).entries().is_empty());
}

#[test]
fn a_new_project_lookup_can_finish_after_the_originating_window_closes() {
    let dir = TempDir::new("adopted-ident");
    let root = dir.0.join("adopted.ltproj");
    let (fake, services) = FakeServices::new().shared();
    let account = TestAccount { state: Arc::new(Mutex::new(ProviderState::Ready)), services };
    let app = crate::tests::app(&egui::Context::default());
    app.application.attach(Guarded::new(Box::new(account)), &app.ctx);
    let mut h = desktop(app);
    let ctx = h.ctx.clone();
    let id = h.state_mut().open_window(&ctx, None);
    let (lookup, send) = crate::services::ident::Running::pending();
    h.state_mut().app(id).unwrap().create_project(crate::project::new::Request {
        element: Default::default(),
        layout: None,
        folder: root.clone(),
        name: "New".into(),
        bytes: vec![5; 4096],
        properties: Default::default(),
        ident: Some(lookup),
        outcome: None,
        original: None,
    });
    assert_eq!(h.state().application.queue().entries().len(), 1);
    h.state_mut().others[0].closing = true;
    h.step();
    assert_eq!(h.state().count(), 1);
    let raw = serde_json::json!({"status":"unknown", "message":"late answer"});
    send.send(le_services::identify::Outcome::Unknown { raw: raw.clone() }).unwrap();
    until(&mut h, |w| w.application.queue().entries().is_empty());
    assert_eq!(Project::open(&root).unwrap().identity(), Some(raw));
    assert_eq!(fake.count("identify "), 0, "the original request must not be repeated");
}

#[test]
fn attaching_the_account_after_several_projects_open_schedules_each_once() {
    let dir = TempDir::new("late-multi-account");
    let mut app = crate::tests::app(&egui::Context::default());
    let first = dir.0.join("first.ltproj");
    let other = dir.0.join("other.ltproj");
    drop(Project::create(&first, "First", vec![1; 4096]).unwrap());
    drop(Project::create(&other, "Other", vec![2; 4096]).unwrap());
    assert!(app.load_project(ProjectTarget::Open(first)));
    let mut h = desktop(app);
    let ctx = h.ctx.clone();
    let id = h.state_mut().open_window(&ctx, Some(other));
    h.step();
    assert!(!h.state_mut().app(id).unwrap().online());
    let (fake, services) = FakeServices::new().shared();
    let account = TestAccount { state: Arc::new(Mutex::new(ProviderState::Ready)), services };
    h.state().application.attach(Guarded::new(Box::new(account)), &ctx);
    until(&mut h, |w| fake.count("identify ") == 2 && w.application.queue().entries().is_empty());
    assert!(h.state().first.project.as_ref().unwrap().identity().is_some());
    assert!(h.state_mut().app(id).unwrap().project.as_ref().unwrap().identity().is_some());
    assert_eq!(fake.count("identify "), 2);
}
