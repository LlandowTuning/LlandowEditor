use super::*;

fn offer(bytes: &[u8]) -> Offer {
    Offer { id: "maps".into(), name: "Map tools".into(), version: "1.0".into(), sha256: le_core::project::fsio::sha256_hex(bytes) }
}

#[test]
fn package_lists_are_bounded_unique_and_keep_the_offered_order() {
    let mut first = offer(b"a");
    let mut second = offer(b"b");
    second.id = "axes".into();
    first.sha256.make_ascii_uppercase();
    let encode = |offers: &[Offer]| serde_json::to_vec(&serde_json::json!({ "packages": offers })).unwrap();
    assert!(parse_offers(&encode(&[])).unwrap().is_empty());
    assert_eq!(parse_offers(&encode(&[first.clone(), second.clone()])).unwrap(), [offer(b"a"), second.clone()]);
    for id in ["maps", "MAPS", "bad/id", "", "nul"] {
        second.id = id.into();
        assert!(parse_offers(&encode(&[first.clone(), second.clone()])).is_err());
    }
    let many: Vec<_> = (0..=MAX_OFFERS).map(|i| Offer { id: format!("p{i}"), ..first.clone() }).collect();
    assert_eq!(parse_offers(&encode(&many[..MAX_OFFERS])).unwrap().len(), MAX_OFFERS);
    assert!(parse_offers(&encode(&many)).is_err());
    assert!(parse_offers(&vec![b' '; MAX_LIST_BYTES + 1]).is_err());
    for bad in [
        Offer { name: " ".into(), ..first.clone() },
        Offer { name: "x".repeat(129), ..first.clone() },
        Offer { version: "v\n1".into(), ..first.clone() },
        Offer { version: "x".repeat(65), ..first.clone() },
        Offer { sha256: "z".repeat(64), ..first.clone() },
        Offer { sha256: "b".repeat(63), ..first },
    ] {
        assert!(parse_offers(&encode(&[bad])).is_err());
    }
}

#[test]
fn a_download_must_match_the_entire_archive_digest_and_errors_never_echo_responses() {
    let archive = b"PK\x03\x04\xff\0";
    let expected = offer(archive);
    let answer = serde_json::to_vec(&serde_json::json!({ "package": STANDARD.encode(archive) })).unwrap();
    assert_eq!(parse_download(&answer, &expected).unwrap(), archive);
    assert!(parse_download(&answer, &offer(&archive[4..])).is_err());
    for raw in [r#"{"package":"private message!"}"#, r#"{"error":"private message"}"#, r#"{"package":"","private message":true}"#] {
        assert!(!parse_download(raw.as_bytes(), &expected).unwrap_err().contains("private message"));
        assert!(!parse_offers(raw.as_bytes()).unwrap_err().contains("private message"));
    }
    assert!(parse_download(br#"{"package":""}"#, &offer(b"")).is_err());
    assert!(parse_download(&vec![b' '; MAX_BASE64 + 1025], &expected).is_err());
}

fn manifest() -> Manifest {
    Manifest::parse(
        r#"
id = "acme"
name = "Acme"
version = "1"
interface = 1
wasm = "a.wasm"
capabilities = ["net"]
hosts = ["login.example.com", "api.example.com"]

[account]
title = "Acme account"
mode = "form"
status = true
fields = [{ id = "user", label = "E-mail" }, { id = "password", label = "Password", secret = true }]

[[commands]]
id = "go"
title = "Go"
"#,
    )
    .unwrap()
}

#[test]
fn a_signed_in_answer_gives_a_session() {
    let a =
        parse_sign_in(br#"{"state":"signed_in","session":"abc","account":"dai@example.com","expires_unix":2000000000}"#, &manifest(), 1000)
            .unwrap();
    let SignInAnswer::SignedIn { session } = a else { panic!() };
    assert_eq!((session.name.as_str(), session.expires_unix), ("dai@example.com", Some(2_000_000_000)));
    assert!(!format!("{session:?}").contains("abc"));
    // No expiry, no account name.
    let a = parse_sign_in(br#"{"state":"signed_in","session":"abc","expires_unix":null}"#, &manifest(), 1000).unwrap();
    assert!(matches!(a, SignInAnswer::SignedIn { .. }));
    // Out of date, empty, too long.
    assert!(
        parse_sign_in(br#"{"state":"signed_in","session":"abc","expires_unix":500}"#, &manifest(), 1000)
            .unwrap_err()
            .contains("out of date")
    );
    assert!(parse_sign_in(br#"{"state":"signed_in","session":""}"#, &manifest(), 1000).is_err());
    let long = format!(r#"{{"state":"signed_in","session":"{}"}}"#, "x".repeat(16 * 1024 + 1));
    assert!(parse_sign_in(long.as_bytes(), &manifest(), 1000).is_err());
    let ok = format!(r#"{{"state":"signed_in","session":"{}"}}"#, "x".repeat(16 * 1024));
    assert!(parse_sign_in(ok.as_bytes(), &manifest(), 1000).is_ok());
    let name = format!(r#"{{"state":"signed_in","session":"s","account":"{}"}}"#, "n".repeat(129));
    assert!(parse_sign_in(name.as_bytes(), &manifest(), 1000).is_err());
}

#[test]
fn a_pending_answer_is_checked_and_the_poll_interval_is_clamped() {
    let a = parse_sign_in(
        br#"{"state":"pending","open_url":"https://login.example.com/device","user_code":"ABCD-1234","poll_seconds":5,"resume":"r1"}"#,
        &manifest(),
        0,
    )
    .unwrap();
    assert_eq!(
        a,
        SignInAnswer::Pending {
            open_url: Some("https://login.example.com/device".into()),
            user_code: Some("ABCD-1234".into()),
            poll_seconds: 5,
            resume: "r1".into()
        }
    );
    for (given, want) in [(0, 2), (1, 2), (2, 2), (10, 10), (30, 30), (31, 30), (3600, 30)] {
        let text = format!(r#"{{"state":"pending","poll_seconds":{given},"resume":"r"}}"#);
        let SignInAnswer::Pending { poll_seconds, .. } = parse_sign_in(text.as_bytes(), &manifest(), 0).unwrap() else { panic!() };
        assert_eq!(poll_seconds, want, "{given}");
    }
    // Nothing to open and no code is fine.
    let SignInAnswer::Pending { open_url, user_code, .. } = parse_sign_in(br#"{"state":"pending","resume":"r"}"#, &manifest(), 0).unwrap()
    else {
        panic!()
    };
    assert_eq!((open_url, user_code), (None, None));
    let big = format!(r#"{{"state":"pending","resume":"{}"}}"#, "r".repeat(16 * 1024 + 1));
    assert!(parse_sign_in(big.as_bytes(), &manifest(), 0).is_err());
}

#[test]
fn a_page_is_opened_only_if_it_is_https_on_a_declared_host() {
    let hosts = manifest().hosts;
    for ok in ["https://login.example.com/x", "https://api.example.com/a?b=c", "https://LOGIN.example.com/"] {
        assert!(check_open_url(ok, &hosts).is_ok(), "{ok}");
    }
    for bad in [
        "http://login.example.com/",
        "https://evil.example/",
        "https://login.example.com.evil.example/",
        "https://login.example.com@evil.example/",
        "https://example.com/",
        "javascript:alert(1)",
        "file:///C:/Windows/System32/calc.exe",
        "https://login.example.com:8443/",
        "https://127.0.0.1/",
        "ms-settings:",
        "",
    ] {
        assert!(check_open_url(bad, &hosts).is_err(), "{bad:?}");
        let text = serde_json::json!({ "state": "pending", "open_url": bad, "resume": "r" }).to_string();
        if !bad.is_empty() {
            assert!(parse_sign_in(text.as_bytes(), &manifest(), 0).is_err(), "{bad:?} in a pending answer");
        }
    }
}

#[test]
fn a_failed_answer_carries_a_message_and_junk_is_refused() {
    let SignInAnswer::Failed { message } = parse_sign_in(br#"{"state":"failed","message":"Wrong password"}"#, &manifest(), 0).unwrap()
    else {
        panic!()
    };
    assert_eq!(message, "Wrong password");
    let SignInAnswer::Failed { message } = parse_sign_in(br#"{"state":"failed"}"#, &manifest(), 0).unwrap() else { panic!() };
    assert!(message.contains("did not work"));
    for junk in
        ["", "null", "[]", r#"{"state":"maybe"}"#, r#"{"state":"signed_in"}"#, r#"{"state":"failed","message":"a\u0007b"}"#, "not json"]
    {
        assert!(parse_sign_in(junk.as_bytes(), &manifest(), 0).is_err(), "{junk:?}");
    }
}

#[test]
fn a_status_answer_becomes_a_state() {
    let m = manifest();
    assert_eq!(parse_status(br#"{"state":"ready"}"#, &m).unwrap(), ProviderState::Ready);
    assert_eq!(
        parse_status(br#"{"state":"needs_sign_in","message":"Session ended"}"#, &m).unwrap(),
        ProviderState::NeedsSignIn { message: "Session ended".into() }
    );
    assert_eq!(
        parse_status(br#"{"state":"needs_sign_in"}"#, &m).unwrap(),
        ProviderState::NeedsSignIn { message: "Acme account: sign in to use this".into() }
    );
    assert_eq!(parse_status(br#"{"state":"needs_configuration","message":"Pick a region"}"#, &m).unwrap().label(), "needs configuration");
    assert_eq!(
        parse_status(br#"{"state":"unavailable","message":"down for maintenance"}"#, &m).unwrap(),
        ProviderState::Unavailable { reason: "down for maintenance".into() }
    );
    for bad in [r#"{"state":"great"}"#, r#"{}"#, "nope", r#"{"state":"ready","message":"a\nb"}"#] {
        assert!(parse_status(bad.as_bytes(), &m).is_err(), "{bad}");
    }
}

#[test]
fn sign_in_arguments_are_only_the_declared_fields() {
    let m = manifest();
    assert!(check_sign_in_args(&m, &serde_json::json!({ "user": "a", "password": "b" })).is_ok());
    assert!(check_sign_in_args(&m, &serde_json::json!({ "user": "a" })).is_ok());
    assert!(check_sign_in_args(&m, &serde_json::json!({ "other": "a" })).is_err());
    assert!(check_sign_in_args(&m, &serde_json::json!({ "user": 5 })).is_err());
    assert!(check_sign_in_args(&m, &serde_json::json!({ "user": "x".repeat(1025) })).is_err());
    assert!(check_sign_in_args(&m, &serde_json::json!([1])).is_err());
    let browser = Manifest::parse(
        r#"id = "b"
name = "B"
version = "1"
interface = 1
wasm = "b.wasm"
capabilities = ["net"]
hosts = ["login.example.com"]

[account]
title = "T"
mode = "browser"

[[commands]]
id = "go"
title = "Go"
"#,
    )
    .unwrap();
    assert!(check_sign_in_args(&browser, &serde_json::json!({})).is_ok());
    assert!(check_sign_in_args(&browser, &serde_json::json!({ "user": "a" })).is_err());
    let marker = "redaction probe";
    let f = SignInFields(serde_json::json!({ "password": marker }).as_object().unwrap().clone());
    assert!(!format!("{f:?}").contains(marker));
}
