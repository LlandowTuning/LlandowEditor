//! The proxy the editor's own requests go through: the update check and its
//! downloads (`updates/catalogue.rs`) and the optional reports
//! (`services/reporting.rs`). Preferences > General > Network chooses between
//! the system setting, no proxy, and one address.
//!
//! The HTTP client (`ureq` 2 without its SOCKS feature) can use one kind of
//! proxy: a plain HTTP proxy that tunnels HTTPS with `CONNECT`. An HTTPS or
//! SOCKS proxy is refused with the reason, here and not by the client, so the
//! user reads why.
//!
//! No user name or password is kept or sent. An address typed with one is
//! refused; one found in the system setting is left out. So an [`Address`]
//! never holds a secret and can be shown and logged as it is.
//!
//! "Use the system setting" reads, in this order: the `HTTPS_PROXY` (or
//! `ALL_PROXY`) variable with `NO_PROXY`, then on Windows the proxy server
//! and its exceptions in Internet Options (`system`). A proxy configuration
//! script and automatic detection cannot be read. A system setting that
//! cannot be used leaves the request going directly, as it did before there
//! was a choice. A proxy of the user's own that cannot be used stops the
//! request: going round the proxy they asked for would be worse.
//!
//! A plugin's requests (`le-ext/src/net.rs`) and an extension's own
//! connections do not come through here.

use std::fmt;
use std::sync::RwLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

mod system;
pub(crate) mod ui;

pub(crate) use system::Internet;

/// The kinds the HTTP client supports, as the Preferences page says it.
pub(crate) const KINDS: &str = "Only an HTTP proxy can be used, written as http://host:port. HTTPS and SOCKS proxies are not supported, and no user name or password is kept.";

/// Which proxy the editor's requests use.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Always directly.
    None,
    /// The address in [`ProxySetting::address`].
    Manual,
    /// What the operating system is set to. Anything unknown reads as this.
    #[default]
    #[serde(other)]
    System,
}

/// The choice as the settings file keeps it. It belongs to this PC and is not
/// exported with the settings.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct ProxySetting {
    pub mode: Mode,
    /// `http://host:port`, or empty. Only an address that [`parse`] accepts is kept.
    pub address: String,
}

impl ProxySetting {
    /// A hand-edited address that would be refused is dropped, so a password
    /// written into the file does not stay there.
    pub(crate) fn tidy(&mut self) {
        match parse(&self.address) {
            Ok(address) => self.address = address.to_string(),
            Err(_) => self.address.clear(),
        }
    }
}

/// An HTTP proxy. It holds no user name and no password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Address {
    host: String,
    port: u16,
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "http://{}:{}", self.host, self.port)
    }
}

/// The proxy in `text` and whether a user name or password stood in it (left out).
fn read(text: &str) -> Result<(Address, bool), String> {
    let text = text.trim().trim_end_matches('/');
    if text.is_empty() {
        return Err("Enter the proxy's address, as in http://proxy:8080.".into());
    }
    let rest = match text.split_once("://") {
        None => text,
        Some((scheme, rest)) => match scheme.to_ascii_lowercase().as_str() {
            "http" => rest,
            "https" => return Err("A proxy that is itself reached over HTTPS is not supported. Use the proxy's http:// address.".into()),
            "socks" | "socks4" | "socks4a" | "socks5" | "socks5h" => {
                return Err("SOCKS proxies are not supported. Use an HTTP proxy, as in http://proxy:8080.".into());
            }
            _ => {
                return Err(format!(
                    "“{scheme}://” is not a kind of proxy the editor can use. Use an HTTP proxy, as in http://proxy:8080."
                ));
            }
        },
    };
    let (signed_in, rest) = match rest.rsplit_once('@') {
        Some((_, rest)) => (true, rest),
        None => (false, rest),
    };
    if rest.contains(['/', '?', '#']) {
        return Err("Give only the proxy's name and port, as in http://proxy:8080.".into());
    }
    if rest.contains(['[', ']']) {
        return Err("An IPv6 address is not supported here. Use the proxy's name or its IPv4 address.".into());
    }
    let Some((host, port)) = rest.rsplit_once(':') else {
        return Err("Add the proxy's port, as in http://proxy:8080.".into());
    };
    let named = !host.is_empty() && host.len() <= 253 && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'));
    if !named {
        return Err("The proxy's name is not a host name or an IPv4 address.".into());
    }
    let port = port.parse::<u16>().ok().filter(|p| *p != 0).ok_or("The proxy's port is a number from 1 to 65535.")?;
    Ok((Address { host: host.to_ascii_lowercase(), port }, signed_in))
}

/// The proxy a user typed. One with a user name or password is refused.
pub(crate) fn parse(text: &str) -> Result<Address, String> {
    match read(text)? {
        (_, true) => Err(
            "The address holds a user name or password. The editor does not keep or send a proxy sign-in: enter the address without it."
                .into(),
        ),
        (address, false) => Ok(address),
    }
}

/// How a request leaves this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Direct,
    Via(Address),
    /// Not at all, and why: the user's own proxy cannot be used.
    Blocked(String),
}

/// A route and, in plain words, where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub route: Route,
    pub why: String,
}

impl Plan {
    fn new(route: Route, why: impl Into<String>) -> Self {
        Plan { route, why: why.into() }
    }
}

/// The variables that name a proxy for an HTTPS request, in the order they are asked.
const VARIABLES: [&str; 4] = ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"];

/// `host` is in a `NO_PROXY` list: named itself, as a domain it lies in, or by `*`.
fn excepted(list: &str, host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    list.split(',').map(|entry| entry.trim().trim_start_matches("*.").trim_start_matches('.').to_ascii_lowercase()).any(|entry| {
        let entry = entry.split(':').next().unwrap_or_default();
        entry == "*" || (!entry.is_empty() && (host == entry || host.ends_with(&format!(".{entry}"))))
    })
}

/// How a request to `host` goes with this choice. `variable` reads the
/// environment and `internet` is the Windows setting, when there is one.
pub(crate) fn plan(setting: &ProxySetting, host: &str, variable: &dyn Fn(&str) -> Option<String>, internet: Option<&Internet>) -> Plan {
    match setting.mode {
        Mode::None => Plan::new(Route::Direct, "No proxy is used, as chosen in Preferences."),
        Mode::Manual => match parse(&setting.address) {
            Ok(address) => Plan::new(Route::Via(address), "The proxy set in Preferences is used."),
            Err(why) => Plan::new(Route::Blocked(why.clone()), why),
        },
        Mode::System => {
            let found = VARIABLES.iter().find_map(|name| Some((*name, variable(name).filter(|v| !v.trim().is_empty())?)));
            if let Some((name, value)) = found {
                let list = variable("NO_PROXY").or_else(|| variable("no_proxy")).unwrap_or_default();
                if excepted(&list, host) {
                    return Plan::new(Route::Direct, format!("The NO_PROXY variable excepts {host}, so no proxy is used."));
                }
                return match read(&value) {
                    Ok((address, false)) => Plan::new(Route::Via(address), format!("The proxy in the {name} variable is used.")),
                    Ok((address, true)) => Plan::new(
                        Route::Via(address),
                        format!("The proxy in the {name} variable is used, without the user name and password that stand in it."),
                    ),
                    Err(why) => Plan::new(Route::Direct, format!("The {name} variable cannot be used, so no proxy is used. {why}")),
                };
            }
            match internet {
                Some(internet) => internet.plan(host),
                None => Plan::new(Route::Direct, "The system names no proxy, so none is used."),
            }
        }
    }
}

/// The choice in use. `None` until it is first asked for or set.
static IN_USE: RwLock<Option<ProxySetting>> = RwLock::new(None);

/// Preferences changed the choice: requests made from now on use it.
pub(crate) fn set(setting: &ProxySetting) {
    // Tests share one process: none of them changes how the others' requests go.
    if cfg!(test) {
        return;
    }
    *IN_USE.write().unwrap_or_else(|e| e.into_inner()) = Some(setting.clone());
}

/// The update check runs before the window has loaded the settings, so the
/// choice is read from the settings file the first time it is needed.
fn in_use() -> ProxySetting {
    if let Some(setting) = IN_USE.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return setting.clone();
    }
    // Tests read neither the real settings file nor this PC's proxy.
    let setting =
        if cfg!(test) { ProxySetting { mode: Mode::None, address: String::new() } } else { crate::app::settings::Settings::load().proxy };
    IN_USE.write().unwrap_or_else(|e| e.into_inner()).get_or_insert(setting).clone()
}

/// How a request to `host` goes with the choice in use and this PC's system setting.
fn plan_now(setting: &ProxySetting, host: &str) -> Plan {
    // The system is asked only when the choice is to follow it.
    let internet = (setting.mode == Mode::System).then(system::internet).flatten();
    plan(setting, host, &|name| std::env::var(name).ok(), internet.as_ref())
}

fn routed(builder: ureq::AgentBuilder, route: &Route) -> ureq::AgentBuilder {
    // The client's own reading of the environment knows no exceptions, so it stays off.
    let builder = builder.try_proxy_from_env(false);
    let blocked = |builder: ureq::AgentBuilder, why: String| {
        // No address is ever found, so no connection is opened.
        builder.resolver(move |_: &str| -> std::io::Result<Vec<std::net::SocketAddr>> { Err(std::io::Error::other(why.clone())) })
    };
    match route {
        Route::Direct => builder,
        Route::Via(address) => match ureq::Proxy::new(address.to_string()) {
            Ok(proxy) => builder.proxy(proxy),
            Err(_) => blocked(builder, "The proxy's address could not be used.".into()),
        },
        Route::Blocked(why) => blocked(builder, why.clone()),
    }
}

/// `builder` with the proxy for requests to `host`, by the choice in use.
/// Called where a request is about to be made, on that request's own thread.
pub(crate) fn agent(builder: ureq::AgentBuilder, host: &str) -> ureq::AgentBuilder {
    routed(builder, &plan_now(&in_use(), host).route)
}

/// What a failed request was, as far as the words for it differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The proxy answered the request to connect with a refusal.
    ProxyRefused,
    /// The proxy asked for a user name and password.
    ProxySignIn,
    NameNotFound,
    NotConnected,
    TimedOut,
    /// The answer did not carry a certificate the editor trusts.
    NotTrusted,
    Other,
}

/// What the Test button found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tried {
    /// The site answered, with this status.
    Answered(u16),
    Failed(Failure),
}

fn failure(error: &ureq::Error) -> Failure {
    use ureq::ErrorKind as K;
    let text = error.to_string().to_ascii_lowercase();
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    let mut timed_out = text.contains("timed out");
    while let Some(e) = source {
        if let Some(io) = e.downcast_ref::<std::io::Error>() {
            timed_out |= matches!(io.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock);
        }
        source = e.source();
    }
    match error.kind() {
        K::ProxyUnauthorized => Failure::ProxySignIn,
        K::ProxyConnect => Failure::ProxyRefused,
        K::Dns => Failure::NameNotFound,
        _ if timed_out => Failure::TimedOut,
        _ if text.contains("certificate") => Failure::NotTrusted,
        K::ConnectionFailed | K::Io => Failure::NotConnected,
        _ => Failure::Other,
    }
}

/// What to tell the user after a test, in plain words. `site` is the host asked for.
pub(crate) fn words(tried: &Tried, plan: &Plan, site: &str) -> String {
    let proxy = match &plan.route {
        Route::Via(address) => Some(address),
        _ => None,
    };
    let said = match (tried, proxy) {
        (Tried::Answered(200), Some(p)) => format!("Reached {site} through the proxy {p}."),
        (Tried::Answered(200), None) => format!("Reached {site} directly."),
        (Tried::Answered(status), _) => format!("Reached {site}, which answered with the unexpected status {status}."),
        (Tried::Failed(Failure::ProxyRefused), Some(p)) => format!("The proxy {p} refused to connect to {site}."),
        (Tried::Failed(Failure::ProxySignIn), Some(p)) => {
            format!(
                "The proxy {p} needs a sign-in. The editor does not keep or send a proxy user name and password, so it cannot use this proxy."
            )
        }
        (Tried::Failed(Failure::NameNotFound), Some(p)) => format!("The proxy's name was not found: {}.", p.host),
        (Tried::Failed(Failure::NameNotFound), None) => {
            format!("The name {site} was not found. This computer may be offline, or may need a proxy to reach the internet.")
        }
        (Tried::Failed(Failure::NotConnected), Some(p)) => format!("Could not connect to the proxy {p}."),
        (Tried::Failed(Failure::NotConnected), None) => format!("Could not connect to {site}."),
        (Tried::Failed(Failure::TimedOut), Some(p)) => format!("Timed out: no answer came through the proxy {p} in time."),
        (Tried::Failed(Failure::TimedOut), None) => format!("Timed out: {site} did not answer in time."),
        (Tried::Failed(Failure::NotTrusted), _) => format!(
            "The answer did not carry a certificate the editor trusts for {site}. A proxy that inspects HTTPS traffic causes this: the editor accepts only the public web certificates built into it."
        ),
        (Tried::Failed(_), _) => format!("The request to {site} failed."),
    };
    format!("{said} {}", plan.why)
}

/// The host of an `https://` address, for the words and the exceptions.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.rsplit_once(':').map_or(host, |(host, _)| host)
}

/// How long a test may take from the request to the answer's headers.
const TEST_LIMIT: Duration = Duration::from_secs(10);

/// Make the request the update check makes for `url` with `setting`, and say
/// what happened. Blocks for up to a little over [`TEST_LIMIT`]: call it off the UI thread.
pub(crate) fn test(setting: &ProxySetting, url: &str) -> String {
    let site = host_of(url);
    let plan = plan_now(setting, site);
    if let Route::Blocked(why) = &plan.route {
        return format!("Nothing was sent. {why}");
    }
    let builder =
        ureq::AgentBuilder::new().redirects(0).timeout_connect(Duration::from_secs(5)).timeout(TEST_LIMIT).max_idle_connections(0);
    let request = routed(builder, &plan.route).build().get(url).set("Accept-Encoding", "identity");
    // Looking up a name has no time limit in the client, so the wait is timed from outside.
    let (answer, answered) = std::sync::mpsc::sync_channel(1);
    let started = std::thread::Builder::new().name("proxy test request".into()).spawn(move || {
        let _ = answer.send(match request.call() {
            Ok(response) => Tried::Answered(response.status()),
            Err(ureq::Error::Status(status, _)) => Tried::Answered(status),
            Err(error) => Tried::Failed(failure(&error)),
        });
    });
    if started.is_err() {
        return "Could not start the test.".into();
    }
    let tried = match answered.recv_timeout(TEST_LIMIT + Duration::from_secs(2)) {
        Ok(tried) => tried,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Tried::Failed(Failure::TimedOut),
        // The request stopped without an answer.
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Tried::Failed(Failure::Other),
    };
    words(&tried, &plan, site)
}

#[cfg(test)]
mod tests;
