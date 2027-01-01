//! The plugin host: arbitrary bytes offered as a plugin's WebAssembly module,
//! with a manifest that asks for every capability and declares one service of
//! each kind. A module that loads is run as a command and then called as each
//! service, under small limits. Nothing may panic, hang, or take more than the
//! limits allow: a plugin is untrusted code and the host is the sandbox.
//!
//! The manifest also asks for `net` and declares an account, so the account
//! operations and `http_request` are reached. The host is given a canned
//! transport, so no socket is ever opened.
#![no_main]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use le_core::Image;
use le_ext::net::testing::Canned;
use le_ext::services::provide_plugin;
use le_ext::{Environment, Grants, Host, Limits, Manifest, RunInput, ServiceCall};
use le_services::ServiceRegistry;
use libfuzzer_sys::fuzz_target;

const MANIFEST: &str = r#"
id = "fuzz"
name = "Fuzz"
version = "1"
interface = 1
revision = 4
wasm = "fuzz.wasm"
capabilities = ["image.read", "maps.read", "edits.propose", "maps.propose", "log", "input.read", "net", "install.serial", "machine.id"]
hosts = ["api.example.com"]

[account]
title = "Fuzz account"
mode = "form"
status = true
fields = [{ id = "user", label = "User" }, { id = "password", label = "Password", secret = true }]

[[settings]]
id = "server"
label = "Server"

[[commands]]
id = "go"
title = "Go"

[[services]]
id = "sum"
kind = "checksum"
title = "Sum"
storage_bytes = 2
corrects = true

[[services]]
id = "who"
kind = "identify"
title = "Who"

[[services]]
id = "conv"
kind = "file-convert"
title = "Convert"
extensions = ["dmp"]

[[services]]
id = "defs"
kind = "map-convert"
title = "Definitions"
extensions = ["def"]
"#;

fuzz_target!(|data: &[u8]| {
    let limits = Limits { memory: 1 << 20, time: Duration::from_millis(50), fuel: 200_000, output: 1 << 16 };
    let transport = Canned::new(vec![Canned::ok(200, "{\"ok\":true}"), Canned::ok(500, "")]);
    let host = Arc::new(Host::with_transport(limits, transport));
    let manifest = Manifest::parse(MANIFEST).expect("the fuzz manifest is valid");
    let Ok(loaded) = host.load_bytes(manifest.clone(), "fuzz", data) else { return };
    let mut grants = Grants::default();
    grants.grant(&manifest, "fuzz", &manifest.requested());
    let cancel = Arc::new(AtomicBool::new(false));

    let input = RunInput {
        command: "go".into(),
        params: Default::default(),
        image: Arc::new(Image::new((0..=255u8).cycle().take(4096).collect())),
        ranges: vec![0..4096],
        selection: false,
        cursor: 0,
        maps: Vec::new(),
        selected_map: None,
        ecu: Default::default(),
        env: Default::default(),
    };
    let _ = host.run(&loaded, &grants, input, cancel.clone());

    // Each service, called directly and then through the adapters the editor uses.
    for (service, op) in [
        ("sum", "compute"),
        ("sum", "correct"),
        ("who", "identify"),
        ("conv", "recognises"),
        ("conv", "convert"),
        ("defs", "recognises"),
        ("defs", "convert"),
    ] {
        let mut call = ServiceCall::new(service, op, serde_json::json!({ "file_name": "x.dmp", "image_len": 16, "image_sha256": "00" }));
        call.image = Arc::new(Image::new(vec![0x5A; 64]));
        call.input = Arc::new(b"some input".to_vec());
        let _ = host.call_service(&loaded, &grants, call, cancel.clone());
    }
    // The account operations, with arguments of every shape the editor can send.
    for (op, args) in [
        ("sign_in", serde_json::json!({ "user": "u", "password": "p" })),
        ("sign_in_poll", serde_json::json!({ "resume": "r" })),
        ("sign_out", serde_json::json!({})),
        ("status", serde_json::json!({})),
    ] {
        let _ = host.call_account(&loaded, &grants, Default::default(), op, args, cancel.clone());
    }
    let environment = Arc::new(Environment::in_memory());
    let mut registry = ServiceRegistry::new();
    let _ = provide_plugin(&host, &loaded, &grants, &environment, &mut registry);
    for (_, c) in registry.file_converters() {
        let _ = c.recognises("x.dmp", b"head");
        let _ = c.convert("x.dmp", b"some input");
    }
    for (_, i) in registry.identifiers() {
        let _ = i.identify(&le_services::IdentifyInput { file_name: Some("x.bin"), bytes: &[1, 2, 3] });
    }
});
