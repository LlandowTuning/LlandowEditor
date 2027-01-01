//! An offline WebAssembly account that serves a real test archive in memory.
//! The only host import is result. No browser, HTTP or real editor state.
use super::*;
use crate::services::extensions::tests::TempDir;
use base64::{Engine, engine::general_purpose::STANDARD};
use egui_kittest::{Harness, kittest::Queryable};
use le_core::project::fsio::sha256_hex;
use le_ext::Limits;

const MANIFEST: &str = r#"
id = "supplier"
name = "Example supplier"
version = "1.0"
interface = 1
revision = 6
wasm = "supplier.wasm"
capabilities = ["net", "log"]
hosts = ["supplier.example.com"]
[account]
title = "Example account"
mode = "browser"
delivery = true
"#;

fn provider(offer: &Offer, archive: &[u8]) -> String {
    let list = serde_json::json!({"packages":[offer]}).to_string();
    let file = serde_json::json!({"package":STANDARD.encode(archive)}).to_string();
    // Both operation names are eight bytes. Select the fixed answer by
    // looking up the requested operation in the host-supplied context.
    format!(
        r#"(module
        (import "lt_ext_v1" "result" (func $result (param i32 i32) (result i32)))
        (memory (export "memory") 16)
        (data (i32.const 32768) "{list}")
        (data (i32.const 65536) "{file}")
        (func (export "lt_ext_version") (result i32) i32.const 1)
        (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
        (func (export "lt_run") (param $p i32) (param $n i32) (result i32)
          (loop $scan
            local.get $p i64.load i64.const {packages} i64.eq
            if i32.const 32768 i32.const {list_len} call $result drop i32.const 0 return end
            local.get $p i64.load i64.const {download} i64.eq
            if i32.const 65536 i32.const {file_len} call $result drop i32.const 0 return end
            local.get $p i32.const 1 i32.add local.set $p
            local.get $n i32.const 1 i32.sub local.tee $n br_if $scan)
          i32.const 1))"#,
        list = list.replace('"', "\\22"),
        file = file.replace('"', "\\22"),
        list_len = list.len(),
        file_len = file.len(),
        packages = i64::from_le_bytes(*b"packages"),
        download = i64::from_le_bytes(*b"download")
    )
}

fn bundle(dir: &TempDir, window: &PluginsWindow) -> (Offer, Vec<u8>) {
    let source = dir.0.join("source");
    le_ext::examples::install(&source, &["ff-runs"]).unwrap();
    let bytes = package::pack(window.manager.host(), &source.join("ff-runs")).unwrap();
    let offer = Offer { id: "ff-runs".into(), name: "Find 0xFF runs".into(), version: "1.0.0".into(), sha256: sha256_hex(&bytes) };
    (offer, bytes)
}

fn request(h: &mut Harness<'_, PluginsWindow>, label: &str) {
    h.get_by_label(label).click();
    for _ in 0..500 {
        let _ = h.run_ok();
        if let Some(d) = &h.state().forms.delivery {
            assert!(d.error.is_none(), "{:?}", d.error);
            if d.pending.is_none() {
                crate::tests::settled(h);
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("account request did not finish");
}

#[test]
fn signed_in_delivery_waits_for_each_click_and_revalidates_the_session_at_review() {
    let dir = TempDir::new("supplier");
    let installed = dir.0.join("installed");
    let destination = installed.join("ff-runs.ltplugin");
    let mut window = PluginsWindow::with_paths(installed, None, None, Limits::default());
    let (offer, bytes) = bundle(&dir, &window);
    let wasm = wat::parse_str(provider(&offer, &bytes)).unwrap();
    let m = Manifest::parse(MANIFEST).unwrap();
    let hash = le_ext::trust::plugin_hash(MANIFEST.as_bytes(), &wasm);
    let loaded = window.manager.host().load_bytes(m.clone(), &hash, &wasm).unwrap();
    window.manager.found.push(Found { folder: dir.0.join("account"), manifest: Ok(m.clone()), hash: hash.clone(), wasm: None });
    window.manager.loaded.insert(hash.clone(), Ok(loaded));
    let env = window.manager.env.clone();
    let sign_in = |sample: &str| env.set_session("supplier", Session::new(sample.into(), "Test user".into(), None).unwrap()).unwrap();
    let mut h = crate::test_harness().with_size([680., 790.]).with_context_setup(crate::theme::apply).build_ui_state(
        move |ui, w: &mut PluginsWindow| {
            w.poll_account();
            w.package_ui(ui.ctx());
            crate::kit::detail_section(ui, Some(icon::PERSON), "Account", |ui| w.account_ui(ui, &m, &hash));
        },
        window,
    );
    let available = "Available plugins…";
    crate::tests::settled(&mut h);
    assert!(h.query_by_label(available).is_none());
    sign_in("initial");
    crate::tests::settled(&mut h);
    assert!(h.query_by_label(available).is_none(), "sign-in alone must not enable a plugin");
    let (m, hash) = h.state().manifest_of("supplier").unwrap();
    h.state_mut().manager.grants.grant(&m, &hash, &m.requested());
    h.state_mut().manager.grants.grants.get_mut(&m.id).unwrap().capabilities.remove(&Capability::Log);
    crate::tests::settled(&mut h);
    assert!(h.query_by_label(available).is_none(), "legacy network-only approval cannot fetch packages");
    h.state_mut().manager.grants.grant(&m, &hash, &m.requested());
    crate::tests::settled(&mut h);
    assert!(h.state().forms.delivery.is_none(), "opening or signing in cannot make a request");
    request(&mut h, available);
    assert!(h.state().package.is_none() && !destination.exists());
    request(&mut h, "Review…");
    h.get_by_label("Install");
    assert!(!destination.exists());
    sign_in("different-session-with-the-same-display-name");
    crate::tests::settled(&mut h);
    assert!(h.state().package.is_none() && h.state().forms.delivery.is_none());
    assert!(!destination.exists());
    request(&mut h, available);
    h.state_mut().save_grants("Access changed".into());
    crate::tests::settled(&mut h);
    assert!(h.state().forms.delivery.is_none());
    request(&mut h, available);
    request(&mut h, "Review…");
    assert!(!destination.exists());
    h.get_by_label("Install").click();
    crate::tests::settled(&mut h);
    assert_eq!(std::fs::read(&destination).unwrap(), bytes);
    let installed = package::read(&destination).unwrap();
    assert_eq!(h.state().manager.grants.status_for(installed.manifest.as_ref().unwrap(), &installed.hash), Status::NotGranted);
    h.state_mut().finish_checks();
}

#[test]
fn reject_another_identity_version_replacement_or_managed_connection() {
    let dir = TempDir::new("supplier-validation");
    let window = PluginsWindow::detached();
    let (offer, bytes) = bundle(&dir, &window);
    let host = window.manager.host();
    let root = dir.0.join("installed");
    let review = package::review_bytes(host, &root, bytes.clone()).unwrap();
    assert!(check_offer(&review, &Offer { id: "another-id".into(), ..offer.clone() }).is_err());
    assert!(check_offer(&review, &Offer { version: "0".into(), ..offer.clone() }).is_err());
    assert!(check_offer(&review, &Offer { name: "Another name".into(), ..offer.clone() }).is_err());
    review.install(false).unwrap();
    let replacement = package::review_bytes(host, &root, bytes).unwrap();
    assert!(check_offer(&replacement, &offer).is_err());

    let archive = package::connection_bytes(
        br#"
id = "example"
connection = "example"
name = "extension Example"
version = "1"
interface = 1
wasm = "connection.wasm"
capabilities = []
"#,
    )
    .unwrap();
    let managed = Offer { id: "example".into(), name: "extension Example".into(), version: "1".into(), sha256: sha256_hex(&archive) };
    let connection = package::review_bytes(host, &root, archive).unwrap();
    assert!(check_offer(&connection, &managed).is_err());
}
