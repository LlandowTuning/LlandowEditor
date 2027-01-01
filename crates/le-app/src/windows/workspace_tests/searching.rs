//! The find window's wider scopes, from the dialog to the window a hit is in.
use super::*;

/// Search for `text` across `scope` in window `id`, chosen as a user does.
fn search(h: &mut Harness<'static, Windows>, id: u64, scope: &str, text: &str) {
    let find = &mut h.state_mut().app(id).unwrap().tools.find;
    find.open();
    find.set_text(text);
    settled(h);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Search across").click();
    settled(h);
    h.get_by_label(scope).click();
    settled(h);
    assert!(h.query_by_label("Replace all").is_none(), "a wider search never replaces");
    h.get_by_label("Search").click();
    // The frame of the click still shows the dialog as it was before the search.
    wait_until(h, "the search to finish", |h| h.query_by_label("Enter searches.").is_none() && h.query_by_label("Searching…").is_none());
}

fn click(h: &mut Harness<'static, Windows>, label: &str) {
    h.get_by_label(label).click();
    settled(h);
}

#[test]
fn a_hit_in_another_version_opens_that_version_at_the_address() {
    let dir = TempDir::new("search-versions-ui");
    let root = dir.0.join("Car.ltproj");
    let mut p = Project::create(&root, "Car", vec![0; 4096]).unwrap();
    let base = p.root_version_id().to_owned();
    let mut bytes = vec![0; 4096];
    bytes[0x345] = 0x5A;
    let tuned = p.import_version(&base, 0, bytes, VersionProps::named("Stage 1")).unwrap();
    p.close();
    let mut h = harness();
    let ctx = h.ctx.clone();
    let a = h.state_mut().open_document(&ctx, root.clone(), Some(base.clone()));
    settled(&mut h);
    search(&mut h, a, "every version of this project", "5a");
    h.get_by_label("1 hit in 1 of 2 versions");
    assert!(h.state_mut().app(a).unwrap().grid.hits().is_empty());
    click(&mut h, "Stage 1 (2): 1 hit");
    click(&mut h, "Open Stage 1 (2) · 0x00000345");
    let w = h.state_mut();
    assert_eq!(w.count(), 3);
    let b = w.others[1].id;
    assert_eq!(w.last_active, Some(b));
    assert_eq!(w.app(b).unwrap().session.document.as_ref().unwrap().version_id, tuned);
    assert_eq!(w.app(b).unwrap().grid.cursor, 0x345);
    assert_eq!(w.app(a).unwrap().grid.cursor, 0);
    // The version is open now: the same hit returns to its window.
    w.app(b).unwrap().grid.jump(0);
    w.first.asks.push(Ask::OpenVersionAt(root.clone(), tuned, w.projects[&root].active_element().element_id.clone(), 0x345));
    settled(&mut h);
    let w = h.state_mut();
    assert_eq!((w.count(), w.app(b).unwrap().grid.cursor), (3, 0x345));
}

#[test]
fn a_hit_in_another_window_brings_it_forward_unless_its_image_has_gone() {
    let dir = TempDir::new("search-windows-ui");
    let mut roots = Vec::new();
    for (name, at) in [("First", 0x100), ("Second", 0x200)] {
        let root = dir.0.join(format!("{name}.ltproj"));
        let mut bytes = vec![0; 4096];
        bytes[at] = 0x5A;
        Project::create(&root, name, bytes).unwrap().close();
        roots.push(root);
    }
    let mut h = harness();
    let ctx = h.ctx.clone();
    let w = h.state_mut();
    let b = w.open_document(&ctx, roots[1].clone(), None);
    let a = w.open_document(&ctx, roots[0].clone(), None);
    // An edit nobody has saved is part of the working copy.
    edit(&mut w.app(b).unwrap().grid, 0x300, 0x5A);
    h.run();
    search(&mut h, a, "every open window", "5a");
    h.get_by_label("3 hits in 2 of 2 windows");
    let name = name_of(h.state_mut().app(b).unwrap());
    click(&mut h, &format!("{name}: 2 hits"));
    click(&mut h, &format!("Open {name} · 0x00000300"));
    let w = h.state_mut();
    assert_eq!(w.last_active, Some(b));
    assert_eq!(w.app(b).unwrap().grid.cursor, 0x300);
    assert_eq!(w.app(a).unwrap().grid.cursor, 0);
    assert!(w.app(b).unwrap().grid.note.is_none(), "nothing changed since the search");
    // An edit since the search: the address is still shown, with a warning that the hit may not be.
    let grid = &mut w.app(b).unwrap().grid;
    let old = (grid.session, grid.image.revision());
    edit(grid, 0x300, 0x00);
    grid.jump(0);
    w.go_to_window(&ctx, a, b, old, 0x300);
    assert_eq!(w.app(b).unwrap().grid.cursor, 0x300);
    assert!(w.app(b).unwrap().grid.note.as_ref().unwrap().contains("edited after the search"));
    assert!(w.acquire(b));
    w.app(b).unwrap().reload_image();
    w.park(b);
    w.app(b).unwrap().grid.jump(0);
    w.go_to_window(&ctx, a, b, old, 0x300);
    assert_eq!(w.app(b).unwrap().grid.cursor, 0, "the searched image has gone");
    assert!(w.app(a).unwrap().grid.note.as_ref().unwrap().contains("Search again"));
}
