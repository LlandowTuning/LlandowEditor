//! Signing in to a plugin's service (`[account]` in `plugin.toml`, interface 1
//! revision 4): the operations the editor calls, and how the plugin's answers
//! are read and checked.
//!
//! The operations travel on the same mechanism as services, under the reserved
//! service id [`ACCOUNT_SERVICE_ID`] (`$account`, which no plugin id can equal:
//! `$` is not allowed in ids). The context's `service` block is
//! `{"id":"$account","kind":"account","contract":1,"op":"sign_in","args":{…}}`.
//!
//! | op | args | answer (given with `result`) |
//! |---|---|---|
//! | `sign_in` | form mode: the typed fields by id; browser mode: `{}` | a [`SignInAnswer`] |
//! | `sign_in_poll` | `{"resume": "…"}` | a [`SignInAnswer`] |
//! | `sign_out` | `{}` | anything: the editor forgets the session whatever it answers |
//! | `status` (only with `status = true`) | `{}` | `{"state": "ready"\|"needs_sign_in"\|"needs_configuration"\|"unavailable", "message": "…"}` |
//!
//! With `delivery = true` (revision 6) a signed-in user can request
//! `packages` with `{}` or `download` with `{"id": "…"}`. See
//! [`parse_offers`] and [`parse_download`].
//!
//! The editor passes what a form collected once, in the call, and keeps none
//! of it. Whatever the plugin answers is checked here before the editor acts on
//! it: sizes, the state names, and above all `open_url`, which is opened in the
//! user's browser only if it is `https` and its host is one of the plugin's
//! declared hosts.

use std::{collections::BTreeSet, fmt};

use base64::{Engine, engine::general_purpose::STANDARD};
use le_services::ProviderState;
use serde::{Deserialize, Serialize};

use crate::env::{MAX_ACCOUNT_NAME, Session};
use crate::manifest::{Manifest, is_safe_id};

pub use crate::manifest::ACCOUNT_SERVICE_ID;

/// The operations, in the order of the table above.
pub const OPS: [&str; 6] = ["sign_in", "sign_in_poll", "sign_out", "status", "packages", "download"];

/// Bound both the number of entries in the UI and the size of the JSON parsed.
pub const MAX_OFFERS: usize = 128;
const MAX_LIST_BYTES: usize = 256 << 10;
/// A single HTTP response worth of archive bytes. With base64 this still
/// fits comfortably inside the 32 MiB default combined output budget.
pub const MAX_DOWNLOAD_BYTES: usize = crate::net::MAX_RESPONSE_BODY;
const MAX_BASE64: usize = MAX_DOWNLOAD_BYTES.div_ceil(3) * 4;

/// The digest covers the entire delivered archive. The package's own
/// manifest and grant hash are checked separately during review.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub version: String,
    pub sha256: String,
}

/// Read an account's package list. Never echo a service response or a field
/// from a rejected offer into the editor's error messages.
pub fn parse_offers(bytes: &[u8]) -> Result<Vec<Offer>, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct List {
        packages: Vec<Offer>,
    }

    if bytes.len() > MAX_LIST_BYTES {
        return Err("The package list is too large.".into());
    }
    let List { mut packages } = serde_json::from_slice(bytes).map_err(|_| "The account returned an invalid package list.")?;
    if packages.len() > MAX_OFFERS {
        return Err(format!("The account can offer at most {MAX_OFFERS} packages at a time."));
    }
    let mut ids = BTreeSet::new();
    for offer in &mut packages {
        if !is_safe_id(&offer.id)
            || offer.name.trim().is_empty()
            || plain(&offer.name, 128).is_err()
            || offer.version.trim().is_empty()
            || plain(&offer.version, 64).is_err()
            || offer.sha256.len() != 64
            || !offer.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("The account offered a package with invalid details.".into());
        }
        if !ids.insert(offer.id.to_ascii_lowercase()) {
            return Err("The account listed the same package more than once.".into());
        }
        offer.sha256.make_ascii_lowercase();
    }
    Ok(packages)
}

/// Decode the chosen archive and verify its byte-for-byte digest before it
/// goes to ordinary package validation. This alone does not authenticate a
/// publisher or authorise installation.
pub fn parse_download(bytes: &[u8], offer: &Offer) -> Result<Vec<u8>, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Download<'a> {
        #[serde(borrow)]
        package: std::borrow::Cow<'a, str>,
    }

    const BAD: &str = "The account returned an invalid package download.";
    if bytes.len() > MAX_BASE64 + 1024 {
        return Err("The package download is too large.".into());
    }
    let Download { package } = serde_json::from_slice(bytes).map_err(|_| BAD)?;
    if package.is_empty() || package.len() > MAX_BASE64 {
        return Err(BAD.into());
    }
    let archive = STANDARD.decode(package.as_bytes()).map_err(|_| BAD)?;
    if archive.len() > MAX_DOWNLOAD_BYTES {
        return Err("The package download is too large.".into());
    }
    if !offer.sha256.eq_ignore_ascii_case(&le_core::project::fsio::sha256_hex(&archive)) {
        return Err("The downloaded package does not match the selected offer. Refresh the list and try again.".into());
    }
    Ok(archive)
}

/// Only the selected package ID is sent to the account. URLs and additional
/// fields are not part of this contract.
pub(crate) fn check_delivery_args(op: &str, args: &serde_json::Value) -> Result<(), String> {
    match (op, args.as_object()) {
        ("packages", Some(args)) if args.is_empty() => Ok(()),
        ("download", Some(args)) if args.len() == 1 && args.get("id").and_then(|id| id.as_str()).is_some_and(is_safe_id) => Ok(()),
        _ => Err("Invalid package request.".into()),
    }
}

/// How long the editor keeps polling a browser sign-in.
pub const POLL_FOR: std::time::Duration = std::time::Duration::from_secs(10 * 60);
/// The polling interval is the plugin's, held between these many seconds.
pub const POLL_RANGE: (u32, u32) = (2, 30);

const MAX_RESUME: usize = 16 * 1024;
const MAX_CODE: usize = 64;
const MAX_MESSAGE: usize = 300;
const MAX_URL: usize = 2048;
const MAX_FIELD: usize = 1024;

/// What a sign-in call answered.
#[derive(Clone, PartialEq, Eq)]
pub enum SignInAnswer {
    /// Signed in: the editor keeps the session and shows the account name.
    SignedIn { session: Session },
    /// The user has to do something elsewhere (usually in the browser), and the
    /// editor asks again with `resume` every `poll_seconds`.
    Pending {
        /// Opened in the browser when the user presses Sign in; already checked
        /// to be https on a declared host.
        open_url: Option<String>,
        /// A code to show the user, who types it on the page.
        user_code: Option<String>,
        poll_seconds: u32,
        /// Handed back, unread, in the next `sign_in_poll`.
        resume: String,
    },
    /// It did not work; the message is shown.
    Failed { message: String },
}

impl fmt::Debug for SignInAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignInAnswer::SignedIn { .. } => f.write_str("SignedIn(..)"),
            SignInAnswer::Pending { poll_seconds, .. } => write!(f, "Pending {{ poll_seconds: {poll_seconds}, .. }}"),
            SignInAnswer::Failed { message } => write!(f, "Failed({message:?})"),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum SignInJson {
    SignedIn {
        session: String,
        #[serde(default)]
        account: String,
        #[serde(default)]
        expires_unix: Option<u64>,
    },
    Pending {
        #[serde(default)]
        open_url: Option<String>,
        #[serde(default)]
        user_code: Option<String>,
        #[serde(default)]
        poll_seconds: Option<u32>,
        #[serde(default)]
        resume: String,
    },
    Failed {
        #[serde(default)]
        message: String,
    },
}

fn plain(text: &str, limit: usize) -> Result<(), String> {
    if text.chars().count() > limit || text.chars().any(char::is_control) {
        return Err(format!("a text of more than {limit} characters, or with a control character"));
    }
    Ok(())
}

/// Whether `url` may be opened in the browser on behalf of a plugin: `https`,
/// port 443, no user name, and a host that is exactly one of `hosts`.
pub fn check_open_url(url: &str, hosts: &[String]) -> Result<(), String> {
    if url.len() > MAX_URL {
        return Err("the page address is too long".into());
    }
    crate::net::check_url(url, hosts).map(|_| ()).map_err(|e| format!("the page it asked to open is not allowed: {}", e.text()))
}

/// Read and check a sign-in answer. `now` is the time (seconds since 1970): a
/// session that is already past its end is refused.
pub fn parse_sign_in(bytes: &[u8], manifest: &Manifest, now: u64) -> Result<SignInAnswer, String> {
    let bad = |why: String| format!("{}: the sign-in answer is not valid: {why}", manifest.name);
    let json: SignInJson = serde_json::from_slice(bytes).map_err(|e| bad(e.to_string()))?;
    match json {
        SignInJson::SignedIn { session, account, expires_unix } => {
            plain(&account, MAX_ACCOUNT_NAME).map_err(|e| bad(format!("the account name is {e}")))?;
            let session = Session::new(session, account, expires_unix).map_err(bad)?;
            if session.is_expired(now) {
                return Err(bad("the session it gave is already out of date".into()));
            }
            Ok(SignInAnswer::SignedIn { session })
        }
        SignInJson::Pending { open_url, user_code, poll_seconds, resume } => {
            if resume.len() > MAX_RESUME {
                return Err(bad(format!("the resume text is longer than {} KiB", MAX_RESUME >> 10)));
            }
            if let Some(c) = &user_code {
                plain(c, MAX_CODE).map_err(|e| bad(format!("the code is {e}")))?;
            }
            let open_url = match open_url.filter(|u| !u.is_empty()) {
                Some(u) => {
                    check_open_url(&u, &manifest.hosts).map_err(bad)?;
                    Some(u)
                }
                None => None,
            };
            let (lo, hi) = POLL_RANGE;
            Ok(SignInAnswer::Pending {
                open_url,
                user_code: user_code.filter(|c| !c.is_empty()),
                poll_seconds: poll_seconds.unwrap_or(5).clamp(lo, hi),
                resume,
            })
        }
        SignInJson::Failed { message } => {
            plain(&message, MAX_MESSAGE).map_err(|e| bad(format!("the message is {e}")))?;
            Ok(SignInAnswer::Failed { message: if message.trim().is_empty() { "the sign-in did not work".to_string() } else { message } })
        }
    }
}

#[derive(Deserialize)]
struct StatusJson {
    state: String,
    #[serde(default)]
    message: String,
}

/// Read a `status` answer into a state. `name` is the plugin's, for the default message.
pub fn parse_status(bytes: &[u8], manifest: &Manifest) -> Result<ProviderState, String> {
    let bad = |why: String| format!("{}: the status answer is not valid: {why}", manifest.name);
    let j: StatusJson = serde_json::from_slice(bytes).map_err(|e| bad(e.to_string()))?;
    plain(&j.message, MAX_MESSAGE).map_err(|e| bad(format!("the message is {e}")))?;
    let title = manifest.account_title().unwrap_or(&manifest.name).to_string();
    let say = |default: String| if j.message.trim().is_empty() { default } else { j.message.clone() };
    match j.state.as_str() {
        "ready" => Ok(ProviderState::Ready),
        "needs_sign_in" => Ok(ProviderState::NeedsSignIn { message: say(format!("{title}: sign in to use this")) }),
        "needs_configuration" => {
            Ok(ProviderState::NeedsConfiguration { message: say(format!("{}: it needs to be configured", manifest.name)) })
        }
        "unavailable" => Ok(ProviderState::Unavailable { reason: say(format!("{} is not available", manifest.name)) }),
        other => Err(bad(format!(
            "\"{}\" is not a state (ready, needs_sign_in, needs_configuration or unavailable)",
            other.chars().take(24).collect::<String>()
        ))),
    }
}

/// The args of a `sign_in` call made from a form: only the declared fields, as
/// text, at most 1 KiB each. Anything else is refused.
pub fn check_sign_in_args(manifest: &Manifest, args: &serde_json::Value) -> Result<(), String> {
    let account = manifest.account.as_ref().ok_or_else(|| format!("{} has no sign-in", manifest.name))?;
    let Some(map) = args.as_object() else { return Err("the sign-in arguments must be a JSON object".into()) };
    match account.mode {
        crate::manifest::AccountMode::Browser => {
            if !map.is_empty() {
                return Err("a browser sign-in takes no arguments".into());
            }
        }
        crate::manifest::AccountMode::Form => {
            for (k, v) in map {
                if !account.fields.iter().any(|f| f.id == *k) {
                    return Err(format!("\"{k}\" is not a field of this sign-in"));
                }
                match v.as_str() {
                    Some(t) if t.len() <= MAX_FIELD => {}
                    _ => return Err(format!("the field \"{k}\" must be text of at most {MAX_FIELD} bytes")),
                }
            }
        }
    }
    Ok(())
}

/// The args of a `sign_in_poll` call.
pub fn poll_args(resume: &str) -> serde_json::Value {
    serde_json::json!({ "resume": resume })
}

/// What the editor passes to a plugin's `sign_in`: debug output says nothing of the values.
pub struct SignInFields(pub serde_json::Map<String, serde_json::Value>);

impl fmt::Debug for SignInFields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SignInFields({} fields)", self.0.len())
    }
}

impl SignInFields {
    pub fn into_args(self) -> serde_json::Value {
        serde_json::Value::Object(self.0)
    }
}

#[cfg(test)]
mod tests;
