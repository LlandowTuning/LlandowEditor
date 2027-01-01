use crate::{Server, protocol::dispatch};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};

#[test]
fn notifications_bad_messages_and_unknown_tools_do_not_reach_the_editor() {
    let no_call = |_: String, _: Value| -> Result<Value, String> { panic!("must not dispatch") };
    for name in ["apply", "read_bytes", "write_bytes", "export", "open", "script", "approve"] {
        let request = json!({"jsonrpc":"2.0","method":"tools/call","params":{"name":name,"arguments":{}}});
        assert_eq!(dispatch(&serde_json::to_vec(&request).unwrap(), no_call), None);
        if name != "apply" {
            let mut request = request;
            request["id"] = json!(2);
            assert_eq!(dispatch(&serde_json::to_vec(&request).unwrap(), no_call).unwrap()["error"]["code"], -32602);
        }
    }
    assert_eq!(dispatch(b"{", no_call).unwrap()["error"]["code"], -32700);
    assert_eq!(dispatch(b"[]", no_call).unwrap()["error"]["code"], -32600);
}

fn send(server: &Server, headers: &str, path: &str, body: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", server.port())).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    write!(s, "POST {path} HTTP/1.1\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut result = String::new();
    s.read_to_string(&mut result).unwrap();
    result
}

#[test]
fn loopback_rejects_bad_bearer_host_origin_path_and_ambiguous_lengths() {
    let s = Server::start(|| {}).unwrap();
    let host = format!("Host: 127.0.0.1:{}\r\n", s.port());
    let key = format!("Authorization: Bearer {}\r\n", s.token());
    let good = format!("{host}{key}");
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    for h in [
        host.clone(),
        format!("{host}Authorization: Bearer wrong\r\n"),
        format!("Host: localhost\r\n{key}"),
        format!("{good}Origin: https://example.invalid\r\n"),
        format!("{good}{key}"),
        format!("{good}{host}"),
    ] {
        assert!(send(&s, &h, "/mcp", body).starts_with("HTTP/1.1 403"));
    }
    assert!(send(&s, &good, "/other", body).starts_with("HTTP/1.1 404"));
    assert!(send(&s, &format!("{good}Content-Length: 12\r\n"), "/mcp", body).starts_with("HTTP/1.1 400"));
    assert!(send(&s, &format!("{good}Transfer-Encoding: chunked\r\n"), "/mcp", body).starts_with("HTTP/1.1 400"));
    assert!(send(&s, &good, "/mcp", body).starts_with("HTTP/1.1 200"));
    assert!(send(&s, &good, "/mcp", r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).starts_with("HTTP/1.1 202"));
    assert!(s.next_call().is_none());
    let next = Server::start(|| {}).unwrap();
    assert!(s.token() != next.token());
}

#[test]
fn an_idle_server_stops_promptly_and_releases_its_port() {
    let s = Server::start(|| {}).unwrap();
    let port = s.port();
    std::thread::sleep(Duration::from_millis(100));
    let started = std::time::Instant::now();
    drop(s);
    // The accept loop blocks while idle; dropping the server must wake it and close the listener.
    while TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(200)).is_ok() {
        assert!(started.elapsed() < Duration::from_secs(1), "the idle server did not stop");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_client_that_trickles_bytes_after_its_answer_does_not_hold_up_the_next_one() {
    let s = Server::start(|| {}).unwrap();
    let mut slow = TcpStream::connect(("127.0.0.1", s.port())).unwrap();
    // Refused for having no token, and then never finished.
    write!(slow, "GET /mcp HTTP/1.1\r\n\r\n").unwrap();
    let trickle = std::thread::spawn(move || {
        // Often enough that no single read on the server's side runs out of time.
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(8) && slow.write_all(b"x").is_ok() {
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let good = format!("Host: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\n", s.port(), s.token());
    assert!(send(&s, &good, "/mcp", r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#).starts_with("HTTP/1.1 200"));
    trickle.join().unwrap();
}

#[test]
fn the_server_names_the_release_it_was_built_as() {
    let body = br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let reply = dispatch(body, |_, _| Err("no tool is called".into())).unwrap();
    assert_eq!(reply["result"]["serverInfo"]["version"], option_env!("LLANDOW_EDITOR_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")));
}
