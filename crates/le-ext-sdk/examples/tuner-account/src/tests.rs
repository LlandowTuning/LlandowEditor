//! All HTTP responses are fixtures. No live service is involved.
use super::*;
use le_ext_sdk::{AccountSession, serde_json};

fn context(signed_in: bool) -> Context {
    let mut ctx: Context = serde_json::from_value(json!({
        "interface": 1, "revision": 6, "command": "", "params": {}, "ranges": [],
        "file_len": 0, "cursor": 0, "selection": false, "selected_map": null, "time_unix": 1000
    }))
    .unwrap();
    if signed_in {
        ctx.account = Some(AccountSession { name: "Example workshop".into(), session: "fixture".into() });
    }
    ctx
}

fn reply(status: u16, body: Value) -> Response {
    Response { status, body: body.to_string().into_bytes(), headers: Default::default() }
}

#[test]
fn browser_approval_opens_once_then_polls_until_approved() {
    let ctx = context(false);
    let start = account_call(&ctx, "sign_in", &json!({}), |req| {
        assert_eq!(req.method, "POST");
        assert_eq!(req.url, "https://tuner.example.com/v1/device/start");
        Ok(reply(200, json!({ "user_code": "DEMO-ABCD", "resume": "sample-flow" })))
    })
    .unwrap();
    assert_eq!(start["state"], "pending");
    assert_eq!(start["open_url"], "https://tuner.example.com/activate");
    assert_eq!(start["user_code"], "DEMO-ABCD");
    let args = json!({ "resume": start["resume"] });
    let waiting = account_call(&ctx, "sign_in_poll", &args, |req| {
        assert_eq!(req.method, "POST");
        assert_eq!(req.url, "https://tuner.example.com/v1/device/poll");
        assert_eq!(serde_json::from_slice::<Value>(&req.body).unwrap(), args);
        Ok(reply(202, json!({})))
    })
    .unwrap();
    assert_eq!(waiting["state"], "pending");
    assert!(waiting["open_url"].is_null());
    assert_eq!(waiting["resume"], start["resume"]);
    let approved = account_call(&ctx, "sign_in_poll", &args, |_| {
        Ok(reply(200, json!({ "name": "Example workshop", "session": "fixture", "expires_in": 3600 })))
    })
    .unwrap();
    assert_eq!(approved, account::signed_in("fixture", "Example workshop", Some(4600)));
}

#[test]
fn expired_flows_and_malformed_answers_finish_without_signing_in() {
    for (status, body) in [
        (403, json!({ "detail": "internal message" })),
        (410, json!({})),
        (200, json!({ "name": "Test", "session": "fixture", "expires_in": 0 })),
        (200, json!({ "name": "Test", "session": "fixture", "expires_in": u64::MAX })),
        (200, json!({ "invalid": "internal message" })),
    ] {
        let result =
            account_call(&context(false), "sign_in_poll", &json!({ "resume": "sample-flow" }), |_| Ok(reply(status, body))).unwrap();
        assert_eq!(result["state"], "failed");
        assert!(!result.to_string().contains("internal message"));
    }
}

#[test]
fn delivery_requests_the_selected_id_and_forwards_only_package_fields() {
    let ctx = context(true);
    let offer = json!({ "id": "example-dyno", "name": "Dyno", "version": "1.2.3", "sha256": "ab".repeat(32) });
    let list = account_call(&ctx, "packages", &json!({}), |req| {
        assert_eq!(req, &Request::get("https://tuner.example.com/v1/packages").bearer("fixture"));
        Ok(reply(200, json!({ "packages": [offer], "extra": "ignored" })))
    })
    .unwrap();
    assert_eq!(list, json!({ "packages": [offer] }));
    let args = json!({ "id": list["packages"][0]["id"] });
    let download = account_call(&ctx, "download", &args, |req| {
        assert_eq!(req, &Request::get("https://tuner.example.com/v1/packages/example-dyno").bearer("fixture"));
        Ok(reply(200, json!({ "package": "AQID", "extra": "ignored" })))
    })
    .unwrap();
    assert_eq!(download, account::download(&[1, 2, 3]));
}

#[test]
fn missing_accounts_and_invalid_ids_do_not_send_requests() {
    for op in ["packages", "download"] {
        let result = account_call(&context(false), op, &json!({ "id": "example-dyno" }), |_| panic!("missing account"));
        assert!(result.is_err());
    }
    for id in ["", "extra/path", "foo?other", "foo#bar"] {
        let result = account_call(&context(true), "download", &json!({ "id": id }), |_| panic!("invalid ID"));
        assert!(result.is_err());
    }
    for status in [401, 403, 404, 500] {
        let result = account_call(&context(true), "packages", &json!({}), |_| Ok(reply(status, json!({"detail": "internal"}))));
        assert!(!result.unwrap_err().contains("internal"));
    }
}

#[test]
fn status_distinguishes_expiry_from_an_outage_and_logout_is_best_effort() {
    let unsigned = account_call(&context(false), "status", &json!({}), |_| panic!("no account")).unwrap();
    assert_eq!(unsigned["state"], "needs_sign_in");
    let ctx = context(true);
    for (status, state) in [(200, "ready"), (401, "needs_sign_in"), (503, "unavailable")] {
        let answer = account_call(&ctx, "status", &json!({}), |req| {
            assert_eq!(req, &Request::get("https://tuner.example.com/v1/account").bearer("fixture"));
            Ok(reply(status, json!({})))
        })
        .unwrap();
        assert_eq!(answer["state"], state);
    }
    let result = account_call(&ctx, "sign_out", &json!({}), |req| {
        assert_eq!(req.method, "POST");
        assert_eq!(req.url, "https://tuner.example.com/v1/logout");
        Err(http::Error::Network("offline".into()))
    })
    .unwrap();
    assert_eq!(result, json!({}));
}
