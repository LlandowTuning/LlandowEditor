//! A plugin that signs in to a web service, kept small to show the pattern.
//!
//! The server is `https://demo.example.com`, declared as the plugin's only
//! host. The editor calls four account operations (`sign_in`, `sign_in_poll`,
//! `sign_out`, `status`); a normal command (`whoami`) uses the session the
//! editor kept. The plugin never stores the session itself and never sees the
//! password again after `sign_in`.

use le_ext_sdk::account::{self, State};
use le_ext_sdk::http::{self, Request};
use le_ext_sdk::serde_json;
use le_ext_sdk::{Context, log, plugin, set_result_json};
use serde::{Deserialize, Serialize};

const BASE: &str = "https://demo.example.com";

#[derive(Serialize)]
struct Login<'a> {
    user: &'a str,
    password: &'a str,
    region: &'a str,
}

#[derive(Deserialize)]
struct LoginAnswer {
    token: String,
    name: String,
    expires_in: u64,
}

fn run(ctx: &Context) -> Result<(), String> {
    match ctx.account_op() {
        Some(("sign_in", args)) => set_result_json(&sign_in(ctx, args)?),
        Some(("sign_out", _)) => set_result_json(&sign_out(ctx)),
        Some(("status", _)) => set_result_json(&status(ctx)),
        // This service signs in in one step, so there is nothing to poll.
        Some(("sign_in_poll", _)) => set_result_json(&account::failed("this sign-in does not wait for anything")),
        Some((op, _)) => Err(format!("no account operation {op}")),
        None => whoami(ctx),
    }
}

fn sign_in(ctx: &Context, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let text = |id: &str| args.get(id).and_then(|v| v.as_str()).unwrap_or("");
    let region = ctx.setting("region").unwrap_or("eu");
    let request = Request::post_json(format!("{BASE}/v1/login"), &Login { user: text("user"), password: text("password"), region })?;
    let response = match http::send(&request) {
        Ok(r) => r,
        // The reason is the editor's plain text; show it as it is.
        Err(e) => return Ok(account::failed(&format!("Could not reach the demo service: {e}"))),
    };
    Ok(match response.status {
        200 => {
            let answer: LoginAnswer = response.json()?;
            let expires = ctx.time_unix.map(|now| now + answer.expires_in);
            account::signed_in(&answer.token, &answer.name, expires)
        }
        401 => account::failed("The e-mail address or password was not accepted."),
        other => account::failed(&format!("The demo service answered {other}.")),
    })
}

fn sign_out(ctx: &Context) -> serde_json::Value {
    // Best effort: the editor forgets the session whatever happens here.
    if let Some(a) = &ctx.account {
        let _ = http::send(&Request::post(format!("{BASE}/v1/logout"), Vec::new()).bearer(&a.session));
    }
    serde_json::json!({})
}

fn status(ctx: &Context) -> serde_json::Value {
    let Some(a) = &ctx.account else { return account::status(State::NeedsSignIn, "Demo service: sign in to use this") };
    match http::send(&Request::get(format!("{BASE}/v1/status")).bearer(&a.session)) {
        Ok(r) if r.ok() => account::status(State::Ready, ""),
        Ok(r) if r.status == 401 => account::status(State::NeedsSignIn, "The demo service no longer accepts this session."),
        Ok(r) => account::status(State::Unavailable, &format!("The demo service answered {}.", r.status)),
        Err(e) => account::status(State::Unavailable, &format!("The demo service could not be reached: {e}")),
    }
}

fn whoami(ctx: &Context) -> Result<(), String> {
    let a = ctx.account.as_ref().ok_or("not signed in")?;
    let r = http::send(&Request::get(format!("{BASE}/v1/me")).bearer(&a.session))?;
    log(&format!("{} ({}): the service answered {} {}", a.name, ctx.setting("region").unwrap_or("eu"), r.status, r.text()));
    Ok(())
}

plugin!(run);
