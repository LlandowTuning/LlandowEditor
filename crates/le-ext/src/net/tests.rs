use super::*;
use std::io::Write;
use std::net::TcpListener;

fn hosts() -> Vec<String> {
    vec!["api.example.com".to_string(), "login.example.com".to_string()]
}

fn req(url: &str) -> String {
    serde_json::json!({ "method": "GET", "url": url }).to_string()
}

fn prep(url: &str) -> Result<HttpRequest, Refusal> {
    prepare(req(url).as_bytes(), &hosts())
}

#[test]
fn only_https_is_allowed() {
    assert!(prep("https://api.example.com/v1/x?y=1").is_ok());
    assert!(prep("HTTPS://api.example.com/").is_ok(), "the scheme is case-insensitive");
    for bad in [
        "http://api.example.com/",
        "ftp://api.example.com/",
        "file:///etc/passwd",
        "ws://api.example.com/",
        "//api.example.com/",
        "api.example.com/",
    ] {
        let e = prep(bad).unwrap_err();
        assert!(matches!(e, Refusal::NotAllowed(_) | Refusal::Bad(_)), "{bad}: {e:?}");
        assert_ne!(e.code(), 0);
    }
    assert_eq!(prep("http://api.example.com/").unwrap_err().code(), code::NOT_ALLOWED);
}

#[test]
fn the_host_must_be_exactly_a_declared_one() {
    let ok = prep("https://API.Example.COM/x").unwrap();
    assert_eq!(ok.host, "api.example.com", "compared after lower-casing");
    assert_eq!(ok.url.host_str(), Some("api.example.com"));
    assert!(prep("https://login.example.com/").is_ok());
    for bad in [
        "https://example.com/",
        "https://api.example.com.evil.example/",
        "https://evil.example/api.example.com",
        "https://xapi.example.com/",
        "https://api.example.com./",
        "https://sub.api.example.com/",
        "https://api.example.com@evil.example/",
        concat!("https://", "user:example", "@api.example.com/"),
        "https://evil.example@api.example.com/",
        "https://api.example.com%40evil.example/",
        "https://127.0.0.1/",
        "https://[::1]/",
        "https://localhost/",
        "https://api.example.com\\@evil.example/",
    ] {
        assert!(prep(bad).is_err(), "{bad} must be refused");
    }
    assert_eq!(prep("https://example.com/").unwrap_err().code(), code::NOT_ALLOWED);
}

#[test]
fn a_non_ascii_host_name_is_refused_and_idna_is_not_applied() {
    // Even when the punycode form of the name is declared, the Unicode spelling is not accepted.
    let declared = vec!["xn--bcher-kva.example".to_string()];
    for bad in [
        "https://b\u{fc}cher.example/",
        "https://B\u{dc}CHER.example/",
        "https://\u{ff41}pi.example.com/",
        "https://api.example.com\u{3002}evil/",
    ] {
        let e = prepare(req(bad).as_bytes(), &declared).unwrap_err();
        assert!(matches!(&e, Refusal::NotAllowed(m) if m.contains("ASCII")), "{bad}: {e:?}");
    }
    assert!(prepare(req("https://xn--bcher-kva.example/").as_bytes(), &declared).is_ok(), "the xn-- form that was declared works");
}

#[test]
fn only_port_443() {
    assert!(prep("https://api.example.com:443/x").is_ok());
    for bad in [
        "https://api.example.com:8443/",
        "https://api.example.com:80/",
        "https://api.example.com:0/",
        "https://api.example.com:/",
        "https://api.example.com:443x/",
    ] {
        assert!(prep(bad).is_err(), "{bad}");
    }
    assert_eq!(prep("https://api.example.com:8443/").unwrap_err().code(), code::NOT_ALLOWED);
}

#[test]
fn the_headers_the_host_frames_are_refused_whatever_the_case() {
    let with = |name: &str| {
        prepare(
            serde_json::json!({ "method": "GET", "url": "https://api.example.com/", "headers": { name: "x" } }).to_string().as_bytes(),
            &hosts(),
        )
    };
    for bad in [
        "Host",
        "host",
        "HOST",
        "Content-Length",
        "content-length",
        "Connection",
        "connection",
        "Transfer-Encoding",
        "TRANSFER-ENCODING",
        "Proxy-Authorization",
        "proxy-connection",
        "Proxy-Anything",
        "Upgrade",
        "TE",
        "Expect",
        "Keep-Alive",
        "Trailer",
    ] {
        let e = with(bad).unwrap_err();
        assert!(matches!(&e, Refusal::Bad(m) if m.contains("set by the editor")), "{bad}: {e:?}");
        assert_eq!(e.code(), code::BAD_REQUEST);
    }
    for ok in ["Authorization", "Content-Type", "Accept", "X-Api-Key", "User-Agent"] {
        assert!(with(ok).is_ok(), "{ok}");
    }
    for bad in ["Bad Name", "a:b", "", "x\ny"] {
        assert!(with(bad).is_err(), "{bad:?}");
    }
    let injected = prepare(
        serde_json::json!({ "method": "GET", "url": "https://api.example.com/", "headers": { "X-A": "a\r\nHost: evil" } })
            .to_string()
            .as_bytes(),
        &hosts(),
    );
    assert!(injected.is_err(), "no header injection");
    let twice = prepare(br#"{"method":"GET","url":"https://api.example.com/","headers":{"X-A":"1","x-a":"2"}}"#, &hosts());
    assert!(twice.unwrap_err().text().contains("twice"));
}

#[test]
fn methods_and_bodies() {
    let post = |body: &str| {
        prepare(serde_json::json!({ "method": "POST", "url": "https://api.example.com/", "body": body }).to_string().as_bytes(), &hosts())
    };
    assert_eq!(post(&B64.encode(b"hello")).unwrap().body, b"hello");
    assert!(post("not base64!!").unwrap_err().text().contains("base64"));
    for m in ["PUT", "DELETE", "GET", "POST"] {
        assert!(
            prepare(serde_json::json!({ "method": m, "url": "https://api.example.com/" }).to_string().as_bytes(), &hosts()).is_ok(),
            "{m}"
        );
    }
    for m in ["PATCH", "get", "CONNECT", "TRACE", "OPTIONS", ""] {
        assert!(
            prepare(serde_json::json!({ "method": m, "url": "https://api.example.com/" }).to_string().as_bytes(), &hosts()).is_err(),
            "{m:?}"
        );
    }
    let get_with_body = prepare(
        serde_json::json!({ "method": "GET", "url": "https://api.example.com/", "body": B64.encode(b"x") }).to_string().as_bytes(),
        &hosts(),
    );
    assert!(get_with_body.unwrap_err().text().contains("no body"));
    assert!(prepare(b"not json", &hosts()).is_err());
    assert!(prepare(br#"{"method":"GET","url":"https://api.example.com/","surprise":1}"#, &hosts()).is_err());
}

#[test]
fn the_request_body_is_at_most_4_mib() {
    let post = |n: usize| {
        prepare(
            serde_json::json!({ "method": "POST", "url": "https://api.example.com/", "body": B64.encode(vec![7u8; n]) })
                .to_string()
                .as_bytes(),
            &hosts(),
        )
    };
    assert_eq!(post(MAX_REQUEST_BODY).unwrap().body.len(), MAX_REQUEST_BODY);
    let e = post(MAX_REQUEST_BODY + 1).unwrap_err();
    assert_eq!(e.code(), code::TOO_LARGE, "{e:?}");
    // A body of many megabytes is refused before it is decoded.
    let e = post(MAX_REQUEST_BODY * 3).unwrap_err();
    assert_eq!(e.code(), code::TOO_LARGE);
}

#[test]
fn a_response_is_encoded_for_the_plugin() {
    let r = HttpResponse { status: 201, headers: BTreeMap::from([("x-a".into(), "b".into())]), body: b"\x00\x01hi".to_vec() };
    let v: serde_json::Value = serde_json::from_slice(&encode_response(&r)).unwrap();
    assert_eq!(v["status"], 201);
    assert_eq!(v["headers"]["x-a"], "b");
    assert_eq!(B64.decode(v["body"].as_str().unwrap()).unwrap(), b"\x00\x01hi");
}

#[test]
fn only_public_addresses_are_allowed() {
    let ip = |s: &str| s.parse::<IpAddr>().unwrap();
    for public in [
        "8.8.8.8",
        "1.1.1.1",
        "93.184.216.34",
        "2606:4700:4700::1111",
        "2a00:1450:4009:81f::200e",
        "172.15.0.1",
        "172.32.0.1",
        "100.63.0.1",
        "100.128.0.1",
    ] {
        assert!(is_public(ip(public)), "{public}");
    }
    for private in [
        "127.0.0.1",
        "127.255.255.255",
        "10.0.0.1",
        "10.255.255.255",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "169.254.169.254",
        "0.0.0.0",
        "0.1.2.3",
        "255.255.255.255",
        "224.0.0.1",
        "100.64.0.1",
        "100.127.255.255",
        "192.0.0.1",
        "192.0.2.1",
        "198.51.100.1",
        "203.0.113.1",
        "198.18.0.1",
        "198.19.255.255",
        "240.0.0.1",
        "::1",
        "::",
        "fe80::1",
        "fc00::1",
        "fd12:3456::1",
        "ff02::1",
        "2001:db8::1",
        "::ffff:127.0.0.1",
        "::ffff:10.1.2.3",
        "::ffff:192.168.0.1",
        "64:ff9b::7f00:1",
        "64:ff9b::a00:1",
        "fec0::1",
        "2002:7f00:1::1",
        "::127.0.0.1",
    ] {
        assert!(!is_public(ip(private)), "{private} must not be public");
    }
    assert!(is_public(ip("::ffff:8.8.8.8")), "an IPv4-mapped public address is public");
}

#[test]
fn a_name_that_resolves_to_a_private_address_is_never_connected_to() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    for answer in ["127.0.0.1", "10.0.0.5", "192.168.1.1", "169.254.1.1", "::1"] {
        let ip: IpAddr = answer.parse().unwrap();
        // The listener is on 127.0.0.1; whatever address the lookup answers, the filter refuses
        // before any connection is made. (The mixed case: one public, one private.)
        let t = SystemTransport::for_tests(move |_, _| Ok(vec![ip]), Duration::from_secs(2), false);
        let request = HttpRequest {
            method: Method::Get,
            url: url::Url::parse(&format!("http://api.example.com:{port}/")).unwrap(),
            host: "api.example.com".into(),
            headers: vec![],
            body: vec![],
        };
        let e = t.send(&request).unwrap_err();
        assert!(matches!(&e, NetError::NotPublic(m) if m.contains("not a public address")), "{answer}: {e:?}");
        assert_eq!(e.code(), code::BLOCKED_ADDRESS);
    }
    let mixed = SystemTransport::for_tests(
        move |_, _| Ok(vec!["8.8.8.8".parse().unwrap(), "127.0.0.1".parse().unwrap()]),
        Duration::from_secs(2),
        false,
    );
    let request = HttpRequest {
        method: Method::Get,
        url: url::Url::parse(&format!("http://api.example.com:{port}/")).unwrap(),
        host: "api.example.com".into(),
        headers: vec![],
        body: vec![],
    };
    assert!(matches!(mixed.send(&request), Err(NetError::NotPublic(_))), "one bad address among good ones refuses the name");
    assert!(listener.accept().is_err(), "nothing connected to the listener");
}

/// A one-shot HTTP server on 127.0.0.1: answers each connection with what `serve` returns for
/// the request text. Returns the port and the number of connections it took.
fn server(serve: impl Fn(&str) -> Vec<u8> + Send + 'static) -> (u16, Arc<Mutex<u32>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(Mutex::new(0u32));
    let count = hits.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { break };
            *count.lock().unwrap() += 1;
            let mut buf = vec![0u8; 8192];
            let n = std::io::Read::read(&mut s, &mut buf).unwrap_or(0);
            let text = String::from_utf8_lossy(&buf[..n]).into_owned();
            let _ = s.write_all(&serve(&text));
            let _ = s.flush();
        }
    });
    (port, hits)
}

fn local(port: u16, path: &str) -> HttpRequest {
    HttpRequest {
        method: Method::Get,
        url: url::Url::parse(&format!("http://api.example.com:{port}{path}")).unwrap(),
        host: "api.example.com".into(),
        headers: vec![],
        body: vec![],
    }
}

/// The real client against a local listener (loopback allowed for the test).
fn real(time: Duration) -> SystemTransport {
    SystemTransport::for_tests(|_, _| Ok(vec!["127.0.0.1".parse().unwrap()]), time, true)
}

#[test]
fn a_redirect_is_not_followed_and_is_handed_back_as_it_is() {
    let (second, second_hits) = server(|_| b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno".to_vec());
    let (first, first_hits) = server(move |_| {
        format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{second}/elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .into_bytes()
    });
    let r = real(Duration::from_secs(5)).send(&local(first, "/start")).unwrap();
    assert_eq!(r.status, 302);
    assert_eq!(r.headers.get("location").map(String::as_str), Some(format!("http://127.0.0.1:{second}/elsewhere").as_str()));
    assert_eq!((*first_hits.lock().unwrap(), *second_hits.lock().unwrap()), (1, 0), "the second server was never asked");
}

#[test]
fn an_error_status_is_an_answer_and_the_request_carries_the_plugins_headers() {
    let (port, _) = server(|req| {
        let echo = req.contains("x-api-key: k1") || req.contains("X-Api-Key: k1");
        format!("HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\nX-Echo: {echo}\r\nConnection: close\r\n\r\nnope").into_bytes()
    });
    let mut r = local(port, "/missing?q=1");
    r.headers.push(("X-Api-Key".into(), "k1".into()));
    let got = real(Duration::from_secs(5)).send(&r).unwrap();
    assert_eq!((got.status, got.body.as_slice()), (404, b"nope".as_slice()));
    assert_eq!(got.headers.get("x-echo").map(String::as_str), Some("true"));
}

#[test]
fn a_response_over_8_mib_is_an_error_and_nothing_partial_is_passed_on() {
    // By its declared length.
    let (port, _) =
        server(|_| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", MAX_RESPONSE_BODY + 1).into_bytes());
    assert_eq!(real(Duration::from_secs(5)).send(&local(port, "/")).unwrap_err(), NetError::TooLarge);
    // Without a length: the body just keeps coming.
    let (port, _) = server(|_| {
        let mut v = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
        v.extend(vec![b'x'; MAX_RESPONSE_BODY + 100]);
        v
    });
    assert_eq!(real(Duration::from_secs(10)).send(&local(port, "/")).unwrap_err(), NetError::TooLarge);
    // Exactly 8 MiB is fine.
    let (port, _) = server(|_| {
        let mut v = format!("HTTP/1.1 200 OK\r\nContent-Length: {MAX_RESPONSE_BODY}\r\nConnection: close\r\n\r\n").into_bytes();
        v.extend(vec![b'x'; MAX_RESPONSE_BODY]);
        v
    });
    assert_eq!(real(Duration::from_secs(10)).send(&local(port, "/")).unwrap().body.len(), MAX_RESPONSE_BODY);
}

#[test]
fn a_request_that_takes_too_long_is_stopped() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let _hold = std::thread::spawn(move || {
        let _conn = listener.accept();
        std::thread::sleep(Duration::from_secs(5));
    });
    let started = std::time::Instant::now();
    let e = real(Duration::from_millis(400)).send(&local(port, "/")).unwrap_err();
    assert!(matches!(e, NetError::Failed(_)), "{e:?}");
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
    assert_eq!(REQUEST_TIME, Duration::from_secs(10), "the real limit");
}

#[test]
fn https_to_something_that_is_not_tls_fails_and_never_falls_back_to_plain_http() {
    let (port, hits) = server(|_| b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi".to_vec());
    let request = HttpRequest { url: url::Url::parse(&format!("https://api.example.com:{port}/")).unwrap(), ..local(port, "/") };
    let e = real(Duration::from_secs(3)).send(&request).unwrap_err();
    assert!(matches!(e, NetError::Failed(_)), "{e:?}");
    let _ = hits;
}

#[test]
fn the_real_transport_resolves_through_the_system_and_refuses_localhost() {
    // "localhost" is resolved by the operating system without any network traffic.
    let t = SystemTransport::new();
    let request = HttpRequest {
        method: Method::Get,
        url: url::Url::parse("https://localhost/").unwrap(),
        host: "localhost".into(),
        headers: vec![],
        body: vec![],
    };
    let e = t.send(&request).unwrap_err();
    assert!(matches!(e, NetError::NotPublic(_)), "{e:?}");
}

#[test]
fn the_user_agent_names_the_release_it_was_built_as() {
    let version = option_env!("LLANDOW_EDITOR_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    assert_eq!(user_agent(), format!("LlandowEditor-plugin/{version}"));
}
