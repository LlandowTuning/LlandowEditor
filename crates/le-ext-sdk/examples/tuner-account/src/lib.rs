//! Example browser approval and account-specific plugin delivery.
//! The editor keeps the session, opens the browser, and reviews each package.
//! The example has no access to ECU files, project contents or the filesystem.

use le_ext_sdk::account::{self, Offer, State};
use le_ext_sdk::http::{self, Request, Response};
use le_ext_sdk::serde_json::{Value, json};
use le_ext_sdk::{Context, log, plugin, set_result_json};
use serde::Deserialize;

const API: &str = "https://tuner.example.com/v1";
const APPROVAL: &str = "https://tuner.example.com/activate";
const POLL_SECONDS: u32 = 5;

fn run(ctx: &Context) -> Result<(), String> {
    if let Some((op, args)) = ctx.account_op() {
        return set_result_json(&account_call(ctx, op, args, http::send)?);
    }
    if ctx.service.is_none() && ctx.command == "whoami" {
        let account = ctx.account.as_ref().ok_or("Sign in to Example Tuning first.")?;
        log(&format!("Signed in as {}.", account.name));
        return Ok(());
    }
    Err("Unknown tuner account command.".into())
}

#[derive(Deserialize)]
struct Approval {
    user_code: String,
    resume: String,
}

#[derive(Deserialize)]
struct Session {
    session: String,
    name: String,
    expires_in: u64,
}

#[derive(Deserialize)]
struct Catalogue {
    packages: Vec<Offer>,
}

#[derive(Deserialize)]
struct Download {
    package: String,
}

// The host already validates plugin IDs. Check the ID again before putting
// it into a single URL path segment.
fn package_id(args: &Value) -> Result<&str, String> {
    args["id"]
        .as_str()
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 64
                && !id.starts_with('.')
                && !id.ends_with('.')
                && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
        .ok_or_else(|| "Invalid package ID.".into())
}

fn account_call(
    ctx: &Context,
    op: &str,
    args: &Value,
    send: impl FnOnce(&Request) -> Result<Response, http::Error>,
) -> Result<Value, String> {
    // Never echo server error bodies, bearer headers or the private poll handle.
    let unavailable = "Example Tuning is unavailable. Try again later.";
    let sign_in = "Sign in to Example Tuning to see your private plugins.";
    match op {
        "sign_in" => {
            let request = Request::post_json(format!("{API}/device/start"), &json!({}))?;
            let Ok(response) = send(&request) else { return Ok(account::failed(unavailable)) };
            if response.status != 200 {
                return Ok(account::failed(unavailable));
            }
            let Ok(flow) = response.json::<Approval>() else { return Ok(account::failed(unavailable)) };
            if flow.resume.is_empty() || flow.user_code.is_empty() {
                return Ok(account::failed(unavailable));
            }
            Ok(account::pending(Some(APPROVAL), Some(&flow.user_code), POLL_SECONDS, &flow.resume))
        }
        "sign_in_poll" => {
            let restart = "Approval expired or was declined. Sign in again to start over.";
            let Some(resume) = args["resume"].as_str().filter(|s| !s.is_empty()) else {
                return Ok(account::failed(restart));
            };
            let request = Request::post_json(format!("{API}/device/poll"), &json!({ "resume": resume }))?;
            let Ok(response) = send(&request) else { return Ok(account::failed(unavailable)) };
            Ok(match response.status {
                202 => account::pending(None, None, POLL_SECONDS, resume),
                200 => {
                    let Ok(grant) = response.json::<Session>() else { return Ok(account::failed(unavailable)) };
                    let Some(expiry) = ctx.time_unix.and_then(|now| now.checked_add(grant.expires_in)) else {
                        return Ok(account::failed(unavailable));
                    };
                    if grant.expires_in == 0 || grant.session.is_empty() {
                        return Ok(account::failed(restart));
                    }
                    account::signed_in(&grant.session, &grant.name, Some(expiry))
                }
                403 | 410 => account::failed(restart),
                _ => account::failed(unavailable),
            })
        }
        "status" => {
            let Some(a) = &ctx.account else { return Ok(account::status(State::NeedsSignIn, sign_in)) };
            Ok(match send(&Request::get(format!("{API}/account")).bearer(&a.session)) {
                Ok(r) if r.ok() => account::status(State::Ready, ""),
                Ok(r) if r.status == 401 => account::status(State::NeedsSignIn, sign_in),
                _ => account::status(State::Unavailable, unavailable),
            })
        }
        "sign_out" => {
            if let Some(a) = &ctx.account {
                let _ = send(&Request::post(format!("{API}/logout"), Vec::new()).bearer(&a.session));
            }
            Ok(json!({}))
        }
        "packages" | "download" => {
            let account = ctx.account.as_ref().ok_or(sign_in)?;
            let url = if op == "packages" { format!("{API}/packages") } else { format!("{API}/packages/{}", package_id(args)?) };
            let response = send(&Request::get(url).bearer(&account.session)).map_err(|_| unavailable)?;
            match response.status {
                401 => Err(sign_in.into()),
                403 | 404 => Err("This account does not have access to the requested plugins.".into()),
                200 if op == "packages" => {
                    let list: Catalogue = response.json().map_err(|_| "Invalid package list.")?;
                    Ok(account::packages(&list.packages))
                }
                200 => {
                    // The endpoint already returns base64. Forward just this
                    // field and leave archive and digest checks to the editor.
                    let download: Download = response.json().map_err(|_| "Invalid package response.")?;
                    Ok(json!({ "package": download.package }))
                }
                _ => Err(unavailable.into()),
            }
        }
        _ => Err("Unknown account operation.".into()),
    }
}

plugin!(run);

#[cfg(test)]
mod tests;
