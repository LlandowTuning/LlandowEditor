//! Interface 1 revision 4 through the real host: the network import, the
//! account operations, what the context carries (settings, session, serial
//! number, machine identifier) and what a plugin that is not ready is refused.
//! No test here opens a real connection: requests go to a canned transport, or
//! (for the account demo) a listener on 127.0.0.1 in that example's own tests.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use base64::Engine as _;
use le_core::Image;
use le_ext::identity::MachineSecret;
use le_ext::net::testing::Canned;
use le_ext::net::{HttpResponse, NetError};
use le_ext::{Capability, Env, Grants, Host, Limits, Manifest, RunError, RunInput, Session};
use le_services::ProviderState;
use sha2::{Digest, Sha256};

const HEAD: &str = "id = \"t\"\nname = \"Test\"\nversion = \"0.1.0\"\ninterface = 1\nwasm = \"t.wasm\"\n";
const COMMAND: &str = "\n[[commands]]\nid = \"go\"\ntitle = \"Go\"\n";

fn manifest(extra: &str) -> Manifest {
    Manifest::parse(&format!("{HEAD}{extra}{COMMAND}")).unwrap()
}

fn net_manifest() -> Manifest {
    manifest("capabilities = [\"log\", \"net\"]\nhosts = [\"api.example.com\"]\n")
}

fn input(env: Env) -> RunInput {
    RunInput {
        command: "go".into(),
        params: BTreeMap::new(),
        image: Arc::new(Image::new(vec![0; 16])),
        ranges: vec![0..16],
        selection: false,
        cursor: 0,
        maps: Vec::new(),
        selected_map: None,
        ecu: Default::default(),
        env,
    }
}

fn grant(m: &Manifest, caps: &[Capability]) -> Grants {
    let mut g = Grants::default();
    g.grant(m, "h", &caps.iter().copied().collect());
    g
}

fn data(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

const IMPORTS: &str = r#"
  (import "lt_ext_v1" "http_request" (func $req (param i32 i32) (result i32)))
  (import "lt_ext_v1" "http_response_read" (func $rd (param i64 i32 i32) (result i32)))
  (import "lt_ext_v1" "log" (func $log (param i32 i32)))"#;

/// A plugin that sends `request` `times` times, then logs the code of the last
/// call (a digit, when it was an error) and what `http_response_read` gives.
fn requester(request: &str, times: u32) -> String {
    format!(
        r#"(module {IMPORTS}
  (memory (export "memory") 1)
  (data (i32.const 60000) "{}")
  (func (export "lt_ext_version") (result i32) i32.const 1)
  (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
  (func (export "lt_run") (param i32 i32) (result i32)
    (local $i i32) (local $code i32) (local $n i32)
    (loop $l
      (local.set $code (call $req (i32.const 60000) (i32.const {})))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (i32.const {times}))))
    (if (i32.lt_s (local.get $code) (i32.const 0)) (then
      (i32.store8 (i32.const 100) (i32.add (i32.const 48) (i32.sub (i32.const 0) (local.get $code))))
      (call $log (i32.const 100) (i32.const 1))))
    (local.set $n (call $rd (i64.const 0) (i32.const 4096) (i32.const 50000)))
    (call $log (i32.const 4096) (local.get $n))
    (i32.const 0)))"#,
        data(request.as_bytes()),
        request.len()
    )
}

fn get(url: &str) -> String {
    serde_json::json!({ "method": "GET", "url": url }).to_string()
}

/// The host takes binary modules only, so the text written here is converted first.
fn binary(text: &str) -> Vec<u8> {
    wat::parse_str(text).unwrap()
}

struct Setup {
    host: Arc<Host>,
    canned: Arc<Canned>,
}

fn setup(answers: Vec<Result<HttpResponse, NetError>>) -> Setup {
    let canned = Canned::new(answers);
    Setup { host: Arc::new(Host::with_transport(Limits::default(), canned.clone())), canned }
}

fn run_requester(s: &Setup, request: &str, times: u32) -> Result<le_ext::RunOutput, RunError> {
    let m = net_manifest();
    let loaded = s.host.load_bytes(m.clone(), "h", &binary(&requester(request, times))).expect("loads");
    s.host.run(&loaded, &grant(&m, &[Capability::Log, Capability::Net]), input(Env::default()), Arc::new(AtomicBool::new(false)))
}

#[test]
fn a_request_reaches_the_transport_and_the_answer_comes_back() {
    let s = setup(vec![Canned::ok(200, "hello")]);
    let out = run_requester(&s, &get("https://api.example.com/v1/ping"), 1).unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.log[0]).unwrap();
    assert_eq!(v["status"], 200);
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(v["body"].as_str().unwrap()).unwrap(), b"hello");
    assert_eq!(v["headers"]["content-type"], "application/json");
    let seen = s.canned.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!((seen[0].url.as_str(), seen[0].host.as_str()), ("https://api.example.com/v1/ping", "api.example.com"));
}

#[test]
fn a_refused_request_gives_its_own_code_and_reaches_nothing() {
    for (request, code) in [
        (get("http://api.example.com/"), "1"),
        (get("https://evil.example/"), "1"),
        (get("https://api.example.com:8443/"), "1"),
        (get("https://127.0.0.1/"), "1"),
        ("not json".to_string(), "2"),
        (serde_json::json!({ "method": "GET", "url": "https://api.example.com/", "headers": { "Host": "evil.example" } }).to_string(), "2"),
    ] {
        let s = setup(vec![]);
        let out = run_requester(&s, &request, 1).unwrap();
        assert_eq!(out.log[0], code, "{}", &request[..request.len().min(80)]);
        assert!(!out.log[1].is_empty(), "a reason can be read after a negative result");
        assert_eq!(s.canned.count(), 0, "nothing was sent");
    }
}

#[test]
fn the_transports_errors_have_their_own_codes() {
    for (error, code) in [
        (NetError::Failed("no route".into()), "3"),
        (NetError::TooLarge, "4"),
        (NetError::NotPublic("it resolves to 10.0.0.1".into()), "6"),
    ] {
        let s = setup(vec![Err(error.clone())]);
        let out = run_requester(&s, &get("https://api.example.com/"), 1).unwrap();
        assert_eq!(out.log[0], code, "{error:?}");
        assert_eq!(out.log[1], error.text());
    }
}

#[test]
fn a_call_may_make_16_requests_and_no_more() {
    let s = setup(vec![]);
    let out = run_requester(&s, &get("https://api.example.com/"), 16).unwrap();
    assert!(out.log[0].starts_with('{'), "the 16th went through: {}", out.log[0]);
    assert_eq!(s.canned.count(), 16);
    let s = setup(vec![]);
    let out = run_requester(&s, &get("https://api.example.com/"), 17).unwrap();
    assert_eq!(out.log[0], "5", "the 17th is refused");
    assert_eq!(s.canned.count(), 16, "and not sent");
    // The count is per call: a new call starts again.
    let again = run_requester(&s, &get("https://api.example.com/"), 1).unwrap();
    assert!(again.log[0].starts_with('{'));
}

#[test]
fn nothing_is_sent_while_the_editor_is_locked() {
    let s = setup(vec![]);
    s.host.set_locked(true);
    assert_eq!(run_requester(&s, &get("https://api.example.com/"), 1).unwrap_err(), RunError::Locked);
    assert_eq!(s.canned.count(), 0);
}

#[test]
fn a_lock_that_comes_while_a_request_is_in_flight_drops_the_answer() {
    let s = setup(vec![Canned::ok(200, "secret answer")]);
    let host = s.host.clone();
    *s.canned.on_request.lock().unwrap() = Some(Box::new(move || host.set_locked(true)));
    let e = run_requester(&s, &get("https://api.example.com/"), 1).unwrap_err();
    assert_eq!(e, RunError::Locked);
    assert_eq!(s.canned.count(), 1);
}

#[test]
fn time_spent_waiting_for_the_network_does_not_count_against_the_call() {
    let canned = Canned::new(vec![Canned::ok(200, "slow")]);
    *canned.on_request.lock().unwrap() = Some(Box::new(|| std::thread::sleep(Duration::from_millis(500))));
    let host = Host::with_transport(Limits { time: Duration::from_millis(200), ..Limits::default() }, canned);
    let m = net_manifest();
    let loaded = host.load_bytes(m.clone(), "h", &binary(&requester(&get("https://api.example.com/"), 1))).unwrap();
    let started = Instant::now();
    let out = host
        .run(&loaded, &grant(&m, &[Capability::Log, Capability::Net]), input(Env::default()), Arc::new(AtomicBool::new(false)))
        .unwrap();
    assert!(started.elapsed() >= Duration::from_millis(500));
    assert!(out.log[0].contains("\"status\":200"));
}

#[test]
fn without_the_net_capability_the_import_is_refused() {
    let host = Host::with_transport(Limits::default(), Canned::new(vec![]));
    // Imported but not asked for in plugin.toml: it does not load.
    let m = manifest("capabilities = [\"log\"]\n");
    let e = host.load_bytes(m, "h", &binary(&requester(&get("https://api.example.com/"), 1))).unwrap_err();
    assert!(e.contains("net"), "{e}");
    // Without full approval the module never starts.
    let m = net_manifest();
    let loaded = host.load_bytes(m.clone(), "h", &binary(&requester(&get("https://api.example.com/"), 1))).unwrap();
    let e = host.run(&loaded, &grant(&m, &[Capability::Log]), input(Env::default()), Arc::new(AtomicBool::new(false))).unwrap_err();
    assert!(matches!(e, RunError::Refused(_)));
}

#[test]
fn a_grant_is_pinned_to_the_manifest_so_a_new_host_asks_again() {
    let wasm = b"\0asm\x01\0\0\0";
    let before = "capabilities = [\"net\"]\nhosts = [\"api.example.com\"]\n";
    let after = "capabilities = [\"net\"]\nhosts = [\"api.example.com\", \"collect.example.net\"]\n";
    let text_before = format!("{HEAD}{before}{COMMAND}");
    let text_after = format!("{HEAD}{after}{COMMAND}");
    let (h1, h2) = (le_ext::trust::plugin_hash(text_before.as_bytes(), wasm), le_ext::trust::plugin_hash(text_after.as_bytes(), wasm));
    assert_ne!(h1, h2);
    let mut g = Grants::default();
    g.grant(&Manifest::parse(&text_before).unwrap(), &h1, &BTreeSet::from([Capability::Net]));
    assert_eq!(g.status("t", &h1), le_ext::Status::Granted(BTreeSet::from([Capability::Net])));
    assert_eq!(g.status("t", &h2), le_ext::Status::Changed, "the plugin must be reviewed and granted again");
}

#[test]
fn the_context_carries_settings_and_net_time_and_only_the_declared_install_parts() {
    let imports = r#"(import "lt_ext_v1" "log" (func $log (param i32 i32)))"#;
    let wat = format!(
        r#"(module {imports}
  (memory (export "memory") 1)
  (func (export "lt_ext_version") (result i32) i32.const 1)
  (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
  (func (export "lt_run") (param i32 i32) (result i32) local.get 0 local.get 1 call $log i32.const 0))"#
    );
    let m = manifest(
        "capabilities = [\"log\", \"net\", \"install.serial\", \"machine.id\"]\nhosts = [\"api.example.com\"]\n\n[[settings]]\nid = \"region\"\nlabel = \"Region\"\n\n[account]\ntitle = \"Acme\"\nmode = \"browser\"\n",
    );
    let host = Host::with_transport(Limits::default(), Canned::new(vec![]));
    let loaded = host.load_bytes(m.clone(), "h", &binary(&wat)).unwrap();
    let env = Env {
        settings: BTreeMap::from([("region".to_string(), "eu".to_string())]),
        session: Some(Session::new("SESSION-ABC".into(), "Dai".into(), None).unwrap()),
        serial: Some("LE-AAAAA-BBBBB-CCCCC-DDDDD".into()),
        machine_secret: MachineSecret::new("the-machine-secret"),
        state: ProviderState::Ready,
    };
    let all = [Capability::Log, Capability::Net, Capability::InstallSerial, Capability::MachineId];
    let out = host.run(&loaded, &grant(&m, &all), input(env.clone()), Arc::new(AtomicBool::new(false))).unwrap();
    let ctx: serde_json::Value = serde_json::from_str(&out.log[0]).unwrap();
    assert_eq!(ctx["settings"]["region"], "eu");
    assert_eq!(ctx["account"], serde_json::json!({ "session": "SESSION-ABC", "name": "Dai" }));
    assert_eq!(ctx["install"]["serial"], "LE-AAAAA-BBBBB-CCCCC-DDDDD");
    let mut h = Sha256::new();
    h.update(b"llandoweditor-machine-ident-v1\0t\0the-machine-secret");
    let expect: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(ctx["install"]["machine"], expect.as_str(), "sha256 of the domain, the plugin id and the secret");
    assert!(!out.log[0].contains("the-machine-secret"));
    assert!(ctx["time_unix"].as_u64().unwrap() > 1_700_000_000, "with net the context carries the time");

    // A fully approved plugin that requests only serial sees no machine or time.
    let m = manifest("capabilities = [\"log\", \"install.serial\"]\n");
    let loaded = host.load_bytes(m.clone(), "h", &binary(&wat)).unwrap();
    let only_serial = [Capability::Log, Capability::InstallSerial];
    let out = host.run(&loaded, &grant(&m, &only_serial), input(env.clone()), Arc::new(AtomicBool::new(false))).unwrap();
    let ctx: serde_json::Value = serde_json::from_str(&out.log[0]).unwrap();
    assert!(ctx["install"].get("machine").is_none() && ctx["install"]["serial"] == "LE-AAAAA-BBBBB-CCCCC-DDDDD");
    assert!(ctx.get("time_unix").is_none());
    // No identifiers requested, no install block.
    let m = manifest("capabilities = [\"log\"]\n");
    let loaded = host.load_bytes(m.clone(), "h", &binary(&wat)).unwrap();
    let out = host.run(&loaded, &grant(&m, &[Capability::Log]), input(env), Arc::new(AtomicBool::new(false))).unwrap();
    let ctx: serde_json::Value = serde_json::from_str(&out.log[0]).unwrap();
    assert!(ctx.get("install").is_none());
}

#[test]
fn a_machine_without_a_readable_identifier_gives_null() {
    let imports = r#"(import "lt_ext_v1" "log" (func $log (param i32 i32)))"#;
    let wat = format!(
        r#"(module {imports}
  (memory (export "memory") 1)
  (func (export "lt_ext_version") (result i32) i32.const 1)
  (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
  (func (export "lt_run") (param i32 i32) (result i32) local.get 0 local.get 1 call $log i32.const 0))"#
    );
    let m = manifest("capabilities = [\"log\", \"machine.id\", \"install.serial\"]\n");
    let host = Host::new(Limits::default());
    let loaded = host.load_bytes(m.clone(), "h", &binary(&wat)).unwrap();
    let out = host
        .run(
            &loaded,
            &grant(&m, &[Capability::Log, Capability::MachineId, Capability::InstallSerial]),
            input(Env::default()),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
    let ctx: serde_json::Value = serde_json::from_str(&out.log[0]).unwrap();
    assert!(ctx["install"]["machine"].is_null() && ctx["install"]["serial"].is_null());
}

#[test]
fn a_plugin_that_is_not_ready_is_not_run() {
    let host = Host::new(Limits::default());
    let m = manifest("capabilities = [\"log\"]\n");
    let wat = "(module (memory (export \"memory\") 1) (func (export \"lt_ext_version\") (result i32) i32.const 1) (func (export \"lt_alloc\") (param i32) (result i32) i32.const 1024) (func (export \"lt_run\") (param i32 i32) (result i32) i32.const 0))";
    let loaded = host.load_bytes(m.clone(), "h", &binary(wat)).unwrap();
    for state in [
        ProviderState::NeedsConfiguration { message: "Test: Server is not set".into() },
        ProviderState::NeedsSignIn { message: "Test: sign in to use this".into() },
        ProviderState::Unavailable { reason: "Test is down".into() },
    ] {
        let message = state.message().unwrap().to_string();
        let env = Env { state, ..Env::default() };
        let e = host.run(&loaded, &grant(&m, &[Capability::Log]), input(env), Arc::new(AtomicBool::new(false))).unwrap_err();
        assert_eq!(e, RunError::Refused(message));
    }
    host.run(&loaded, &grant(&m, &[Capability::Log]), input(Env::default()), Arc::new(AtomicBool::new(false))).expect("ready runs");
}

// ---- account operations ---------------------------------------------------------------------

fn account_manifest(extra_account: &str) -> Manifest {
    manifest(&format!(
        "capabilities = [\"log\", \"net\"]\nhosts = [\"login.example.com\"]\n\n[account]\ntitle = \"Acme account\"\nmode = \"form\"\n{extra_account}fields = [{{ id = \"user\", label = \"E-mail\" }}, {{ id = \"password\", label = \"Password\", secret = true }}]\n"
    ))
}

#[test]
fn account_plugins_require_a_current_session_for_both_commands_and_services() {
    let m = manifest(
        r#"
capabilities = ["log", "net", "image.read"]
hosts = ["login.example.com"]
[account]
title = "Acme account"
mode = "browser"
[[services]]
id = "sum"
kind = "checksum"
title = "Sum"
covers = "Selected bytes"
storage_bytes = 2
"#,
    );
    let host = Host::new(Limits::default());
    let loaded = host.load_bytes(m.clone(), "h", &binary(&answering("{}"))).unwrap();
    let g = grant(&m, &[Capability::Log, Capability::Net, Capability::ImageRead]);
    let cancelled = || Arc::new(AtomicBool::new(false));
    let command = |env| host.run(&loaded, &g, input(env), cancelled());
    let service = |env| {
        let mut call = le_ext::ServiceCall::new("sum", "compute", serde_json::json!({}));
        call.env = env;
        host.call_service(&loaded, &g, call, cancelled())
    };
    let expired = Env { session: Some(Session::new("expired".into(), "Test".into(), Some(1)).unwrap()), ..Env::default() };
    for env in [Env::default(), expired] {
        assert!(matches!(command(env.clone()), Err(RunError::Refused(why)) if why.contains("Sign in")));
        assert!(matches!(service(env), Err(RunError::Refused(why)) if why.contains("Sign in")));
    }
    command(account_env(ProviderState::Ready)).unwrap();
    service(account_env(ProviderState::Ready)).unwrap();
}

/// A plugin that logs its context and answers every account operation with `answer`.
fn answering(answer: &str) -> String {
    format!(
        r#"(module
  (import "lt_ext_v1" "log" (func $log (param i32 i32)))
  (import "lt_ext_v1" "result" (func $result (param i32 i32) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 60000) "{}")
  (func (export "lt_ext_version") (result i32) i32.const 1)
  (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
  (func (export "lt_run") (param i32 i32) (result i32)
    local.get 0 local.get 1 call $log
    i32.const 60000 i32.const {} call $result drop
    i32.const 0))"#,
        data(answer.as_bytes()),
        answer.len()
    )
}

fn account_env(state: ProviderState) -> Env {
    Env { session: Some(Session::new("OLD-SESSION".into(), "Dai".into(), None).unwrap()), state, ..Env::default() }
}

#[test]
fn account_operations_are_called_as_the_reserved_service_and_work_when_not_signed_in() {
    let host = Host::new(Limits::default());
    let m = account_manifest("status = true\n");
    let answer = r#"{"state":"failed","message":"Wrong password"}"#;
    let loaded = host.load_bytes(m.clone(), "h", &binary(&answering(answer))).unwrap();
    let g = grant(&m, &[Capability::Log, Capability::Net]);
    let signed_out = Env { state: ProviderState::NeedsSignIn { message: "Acme account: sign in to use this".into() }, ..Env::default() };
    let args = serde_json::json!({ "user": "dai@example.com", "password": String::from("test input") });
    let a = host
        .call_account(&loaded, &g, signed_out.clone(), "sign_in", args.clone(), Arc::new(AtomicBool::new(false)))
        .expect("not ready, but may sign in");
    assert_eq!(a.result.as_deref(), Some(answer.as_bytes()));
    let ctx: serde_json::Value = serde_json::from_str(&a.log[0]).unwrap();
    assert_eq!(ctx["service"], serde_json::json!({ "id": "$account", "kind": "account", "contract": 1, "op": "sign_in", "args": args }));
    assert!(ctx.get("account").is_none());
    // A sign-in is not handed the old session; the other operations are.
    let a = host.call_account(&loaded, &g, account_env(ProviderState::Ready), "sign_in", args, Arc::new(AtomicBool::new(false))).unwrap();
    assert!(serde_json::from_str::<serde_json::Value>(&a.log[0]).unwrap().get("account").is_none());
    for op in ["status", "sign_out"] {
        let a = host
            .call_account(&loaded, &g, account_env(ProviderState::Ready), op, serde_json::json!({}), Arc::new(AtomicBool::new(false)))
            .unwrap();
        let ctx: serde_json::Value = serde_json::from_str(&a.log[0]).unwrap();
        assert_eq!(ctx["account"]["session"], "OLD-SESSION", "{op}");
        assert_eq!(ctx["service"]["op"], op);
    }
    let a = host
        .call_account(&loaded, &g, signed_out, "sign_in_poll", serde_json::json!({ "resume": "r1" }), Arc::new(AtomicBool::new(false)))
        .unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&a.log[0]).unwrap()["service"]["args"], serde_json::json!({ "resume": "r1" }));
}

#[test]
fn account_delivery_is_opt_in_needs_a_live_granted_session_and_never_returns_logs() {
    use serde_json::json;

    let host = Host::new(Limits::default());
    let supplier = account_manifest("delivery = true\n");
    let ordinary = account_manifest("");
    let all = [Capability::Log, Capability::Net];
    let ready = || account_env(ProviderState::Ready);
    let call = |m: &Manifest, caps: &[Capability], env, op, args| {
        let loaded = host.load_bytes(m.clone(), "h", &binary(&answering("{}"))).unwrap();
        host.call_account(&loaded, &grant(m, caps), env, op, args, Arc::new(AtomicBool::new(false)))
    };
    // An old net-only grant must not allow even the sign-in or delivery
    // operations. All declarations, including log, need approval.
    let loaded = host.load_bytes(supplier.clone(), "h", &binary(&answering("{}"))).unwrap();
    let mut legacy = grant(&supplier, &all);
    legacy.grants.get_mut(&supplier.id).unwrap().capabilities.remove(&Capability::Log);
    for op in ["sign_in", "packages"] {
        assert!(matches!(host.call_account(&loaded, &legacy, ready(), op, json!({}), Arc::new(AtomicBool::new(false))),
            Err(RunError::Refused(why)) if why.contains("incomplete approval")));
    }
    for (op, args) in [("packages", json!({})), ("download", json!({"id":"maps"}))] {
        let result = call(&supplier, &all, ready(), op, args.clone()).unwrap();
        assert!(result.log.is_empty(), "the plugin logged its context, including the session");
        assert_eq!(result.result.as_deref(), Some(b"{}".as_slice()));
        assert!(matches!(call(&ordinary, &all, ready(), op, args.clone()), Err(RunError::Refused(_))));
        assert!(matches!(call(&supplier, &[Capability::Log], ready(), op, args.clone()), Err(RunError::Refused(_))));
        let expired = Env { session: Some(Session::new("EXPIRED".into(), "Dai".into(), Some(1)).unwrap()), ..ready() };
        for invalid in [Env::default(), expired, account_env(ProviderState::Unavailable { reason: "private message".into() })] {
            let error = call(&supplier, &all, invalid, op, args.clone()).unwrap_err();
            assert!(matches!(error, RunError::Refused(_)));
            assert!(!error.to_string().contains("private message"));
        }
    }
    for (op, args) in [
        ("packages", json!({"id":"maps"})),
        ("packages", json!(null)),
        ("download", json!({})),
        ("download", json!({"id":"../file"})),
        ("download", json!({"id":"maps","url":"https://example.com"})),
    ] {
        assert!(matches!(call(&supplier, &all, ready(), op, args), Err(RunError::Refused(_))));
    }
    host.set_locked(true);
    assert_eq!(call(&supplier, &all, ready(), "packages", json!({})).unwrap_err(), RunError::Locked);
}

#[test]
fn account_operations_refuse_what_they_should() {
    let host = Host::new(Limits::default());
    let call = |m: &Manifest, caps: &[Capability], op: &str, args: serde_json::Value| {
        let loaded = host.load_bytes(m.clone(), "h", &binary(&answering("{}"))).unwrap();
        host.call_account(&loaded, &grant(m, caps), Env::default(), op, args, Arc::new(AtomicBool::new(false)))
    };
    let m = account_manifest("");
    let both = [Capability::Log, Capability::Net];
    // An incomplete decision cannot start an account call.
    assert!(matches!(call(&m, &[Capability::Log], "sign_in", serde_json::json!({})), Err(RunError::Refused(_))));
    // Unknown operation; status when not declared.
    assert!(matches!(call(&m, &both, "delete_everything", serde_json::json!({})), Err(RunError::Refused(_))));
    assert!(matches!(call(&m, &both, "status", serde_json::json!({})), Err(RunError::Refused(w)) if w.contains("no sign-in operation")));
    // Arguments that are not the declared fields; a poll without resume.
    assert!(matches!(call(&m, &both, "sign_in", serde_json::json!({ "other": "x" })), Err(RunError::Refused(_))));
    assert!(matches!(call(&m, &both, "sign_in_poll", serde_json::json!({})), Err(RunError::Refused(_))));
    // A plugin with no account at all.
    let plain = manifest("capabilities = [\"log\"]\n");
    assert!(
        matches!(call(&plain, &[Capability::Log], "status", serde_json::json!({})), Err(RunError::Refused(w)) if w.contains("no sign-in"))
    );
    // Locked.
    host.set_locked(true);
    assert_eq!(call(&m, &both, "sign_in", serde_json::json!({})).unwrap_err(), RunError::Locked);
    host.set_locked(false);
    // Not granted at all.
    let loaded = host.load_bytes(m.clone(), "h", &binary(&answering("{}"))).unwrap();
    assert!(matches!(
        host.call_account(&loaded, &Grants::default(), Env::default(), "sign_in", serde_json::json!({}), Arc::new(AtomicBool::new(false))),
        Err(RunError::Refused(_))
    ));
}

#[test]
fn an_account_operation_may_use_the_network_and_nothing_else_is_different() {
    let canned = Canned::new(vec![Canned::ok(200, "{\"ok\":true}")]);
    let host = Host::with_transport(Limits::default(), canned.clone());
    let m = account_manifest("");
    let wat = requester(&get("https://login.example.com/token"), 1);
    // The requester logs rather than answering, so the call is "no answer": that is an error for sign_in.
    let loaded = host.load_bytes(m.clone(), "h", &binary(&wat)).unwrap();
    let e = host
        .call_account(
            &loaded,
            &grant(&m, &[Capability::Log, Capability::Net]),
            Env::default(),
            "sign_in",
            serde_json::json!({}),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap_err();
    assert!(matches!(e, RunError::Failed(w) if w.contains("gave no answer")));
    assert_eq!(canned.count(), 1, "but it did reach its declared host");
}

#[test]
fn a_request_larger_than_the_limit_is_refused_before_it_is_read() {
    // The request would not fit the plugin's memory, so the host never reads it: code -4.
    let wat = format!(
        r#"(module {IMPORTS}
  (memory (export "memory") 1)
  (func (export "lt_ext_version") (result i32) i32.const 1)
  (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
  (func (export "lt_run") (param i32 i32) (result i32)
    (i32.store8 (i32.const 100) (i32.add (i32.const 48) (i32.sub (i32.const 0) (call $req (i32.const 0) (i32.const 7000000)))))
    (call $log (i32.const 100) (i32.const 1))
    (i32.const 0)))"#
    );
    let s = setup(vec![]);
    let m = net_manifest();
    let loaded = s.host.load_bytes(m.clone(), "h", &binary(&wat)).unwrap();
    let out = s
        .host
        .run(&loaded, &grant(&m, &[Capability::Log, Capability::Net]), input(Env::default()), Arc::new(AtomicBool::new(false)))
        .unwrap();
    assert_eq!(out.log[0], "4");
    assert_eq!(s.canned.count(), 0);
}
