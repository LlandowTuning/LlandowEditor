//! The `account-demo` example plugin, built for wasm32 and run through the real
//! host and the account operations, against a small server on 127.0.0.1 (the
//! test-only `Loopback` transport sends its requests there instead of to
//! demo.example.com; the rules about hosts, https and addresses are tested in
//! `net.rs` and in the transport's own tests). No real network is used.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use le_core::Image;
use le_ext::account::{SignInAnswer, parse_sign_in, parse_status};
use le_ext::net::testing::Loopback;
use le_ext::{Environment, Grants, Host, Limits, RunInput, trust};
use le_services::ProviderState;

const SAMPLE_INPUT: &str = "sample form input";

#[derive(Default)]
struct Seen {
    /// (method, path, authorization, body)
    requests: Vec<(String, String, String, String)>,
}

/// A server for the demo service: POST /v1/login, GET /v1/status, GET /v1/me, POST /v1/logout.
fn server(session_good: Arc<AtomicBool>) -> (u16, Arc<Mutex<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { break };
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            let (head_end, length) = loop {
                let n = s.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break (0, 0);
                }
                raw.extend_from_slice(&buf[..n]);
                if let Some(p) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..p]).to_ascii_lowercase();
                    let len = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    break (p + 4, len);
                }
            };
            while head_end > 0 && raw.len() < head_end + length {
                let n = s.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
            }
            let head = String::from_utf8_lossy(&raw[..head_end.saturating_sub(4)]).into_owned();
            let body = String::from_utf8_lossy(&raw[head_end.min(raw.len())..]).into_owned();
            let mut first = head.lines().next().unwrap_or("").split_whitespace();
            let (method, path) = (first.next().unwrap_or("").to_string(), first.next().unwrap_or("").to_string());
            let auth = head
                .lines()
                .find_map(|l| l.strip_prefix("Authorization: ").or_else(|| l.strip_prefix("authorization: ")))
                .unwrap_or("")
                .to_string();
            log.lock().unwrap().requests.push((method.clone(), path.clone(), auth.clone(), body.clone()));
            let authorised = session_good.load(Ordering::SeqCst) && auth == "Bearer TOKEN-1";
            let (status, text) = match (method.as_str(), path.as_str()) {
                ("POST", "/v1/login") => {
                    let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
                    if v["user"] == "dai@example.com" && v["password"] == SAMPLE_INPUT {
                        (200, r#"{"token":"TOKEN-1","name":"Dai","expires_in":3600}"#.to_string())
                    } else {
                        (401, "{}".to_string())
                    }
                }
                ("GET", "/v1/status") => if authorised { (200, "{}") } else { (401, "{}") }.into_status(),
                ("GET", "/v1/me") => if authorised { (200, r#"{"me":"Dai"}"#) } else { (401, "{}") }.into_status(),
                ("POST", "/v1/logout") => (200, "{}".to_string()),
                _ => (404, "{}".to_string()),
            };
            let reply = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
            let _ = s.write_all(reply.as_bytes());
        }
    });
    (port, seen)
}

trait IntoStatus {
    fn into_status(self) -> (u16, String);
}

impl IntoStatus for (i32, &str) {
    fn into_status(self) -> (u16, String) {
        (self.0 as u16, self.1.to_string())
    }
}

fn no_cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

#[test]
fn the_account_demo_signs_in_reports_its_status_and_runs_its_command() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin-folders").join("account-demo");
    let _ = std::fs::remove_dir_all(&root);
    le_ext::examples::install(&root, &["account-demo"]).unwrap();
    let found = trust::discover(&root).remove(0);

    let session_good = Arc::new(AtomicBool::new(true));
    let (port, seen) = server(session_good.clone());
    let host = Host::with_transport(Limits::default(), Arc::new(Loopback { port }));
    let loaded = host.load(&found).expect("loads");
    let m = loaded.manifest.clone();
    assert_eq!(m.required_revision(), 4);
    let mut grants = Grants::default();
    grants.grant(&m, &loaded.hash, &m.requested());
    let granted = m.requested();
    let environment = Environment::in_memory();

    // Not signed in: its state says so without running any of its code.
    assert_eq!(environment.state_of(&m, &granted), ProviderState::NeedsSignIn { message: "Demo service: sign in to use this".into() });
    assert!(seen.lock().unwrap().requests.is_empty(), "working out the state asked nobody");
    let env = || environment.env_for(&m, &granted).unwrap();
    let command = |env: le_ext::Env| RunInput {
        command: "whoami".into(),
        params: Default::default(),
        image: Arc::new(Image::new(Vec::new())),
        ranges: vec![],
        selection: false,
        cursor: 0,
        maps: vec![],
        selected_map: None,
        ecu: Default::default(),
        env,
    };
    // Its command is refused with that message.
    let e = host.run(&loaded, &grants, command(env()), no_cancel()).unwrap_err();
    assert_eq!(e, le_ext::RunError::Refused("Demo service: sign in to use this".into()));

    // A wrong password: failed, with the plugin's message.
    let wrong = serde_json::json!({ "user": "dai@example.com", "password": "wrong" });
    let a = host.call_account(&loaded, &grants, env(), "sign_in", wrong, no_cancel()).unwrap();
    let answer = parse_sign_in(a.result.as_deref().unwrap(), &m, 1_000).unwrap();
    assert_eq!(answer, SignInAnswer::Failed { message: "The e-mail address or password was not accepted.".into() });

    // The right one, with the region setting changed first.
    environment.set_setting(&m, "region", "us").unwrap();
    let right = serde_json::json!({ "user": "dai@example.com", "password": SAMPLE_INPUT });
    let a = host.call_account(&loaded, &grants, env(), "sign_in", right, no_cancel()).unwrap();
    let SignInAnswer::SignedIn { session } = parse_sign_in(a.result.as_deref().unwrap(), &m, 1_000).unwrap() else {
        panic!("not signed in")
    };
    assert_eq!(session.name, "Dai");
    assert!(session.expires_unix.unwrap() > 1_700_000_000, "the expiry is the time the editor gave plus expires_in");
    assert!(a.log.iter().all(|l| !l.contains(SAMPLE_INPUT) && !l.contains("TOKEN-1")), "nothing secret in the plugin console");
    {
        let seen = seen.lock().unwrap();
        let login = seen.requests.last().unwrap();
        assert_eq!((login.0.as_str(), login.1.as_str()), ("POST", "/v1/login"));
        assert!(login.3.contains("\"region\":\"us\""), "the setting reached the plugin: {}", login.3);
    }
    environment.set_session(&m.id, session).unwrap();
    assert_eq!(environment.state_of(&m, &granted), ProviderState::Ready);

    // Status asks the server with the session.
    let a = host.call_account(&loaded, &grants, env(), "status", serde_json::json!({}), no_cancel()).unwrap();
    assert_eq!(parse_status(a.result.as_deref().unwrap(), &m).unwrap(), ProviderState::Ready);
    assert_eq!(seen.lock().unwrap().requests.last().unwrap().2, "Bearer TOKEN-1");

    // The command works and sees the session and the setting.
    let out = host.run(&loaded, &grants, command(env()), no_cancel()).unwrap();
    assert!(out.log[0].starts_with("Dai (us): the service answered 200"), "{:?}", out.log);

    // The server stops accepting the session: status says so and the state follows.
    session_good.store(false, Ordering::SeqCst);
    let a = host.call_account(&loaded, &grants, env(), "status", serde_json::json!({}), no_cancel()).unwrap();
    let state = parse_status(a.result.as_deref().unwrap(), &m).unwrap();
    assert_eq!(state, ProviderState::NeedsSignIn { message: "The demo service no longer accepts this session.".into() });
    environment.set_status(&m.id, Some(state));
    assert_eq!(environment.state_of(&m, &granted).label(), "needs sign-in");
    assert!(host.run(&loaded, &grants, command(env()), no_cancel()).is_err(), "and the command is refused again");

    // Signing out: the plugin is asked, the editor forgets the session whatever it answers.
    session_good.store(true, Ordering::SeqCst);
    host.call_account(&loaded, &grants, env(), "sign_out", serde_json::json!({}), no_cancel()).unwrap();
    assert_eq!(seen.lock().unwrap().requests.last().unwrap().1, "/v1/logout");
    environment.clear_session(&m.id).unwrap();
    assert!(matches!(environment.state_of(&m, &granted), ProviderState::NeedsSignIn { .. }));
}
