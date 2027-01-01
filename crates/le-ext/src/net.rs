//! The network a sandboxed plugin may reach, and the rules it is held to.
//!
//! A plugin gets the network only through the host import `http_request`, only
//! with the `net` capability, and only to the hosts it lists in `plugin.toml`
//! (`hosts`) and the user accepted when granting. What the host enforces, for
//! every request (each rule has a test):
//!
//! 1. **HTTPS only.** `http://` and every other scheme are refused.
//! 2. **The host must equal a declared host.** Compared after lower-casing the
//!    ASCII host name; IDNA is not applied, so a non-ASCII host name is refused.
//!    No user name, no `\`, no IP address, no wildcard.
//! 3. **Port 443 only** (a written `:443` is accepted, any other port is not).
//! 4. **No redirects are followed.** A 3xx is handed to the plugin as it is.
//! 5. **TLS certificates are always verified**, against the bundled web roots.
//!    There is no switch for this anywhere: not in a manifest, a setting or a
//!    request. (`ureq` with its default `rustls` backend and no way to turn
//!    verification off is the only client in the build.)
//! 6. **Forbidden request headers:** `Host`, `Content-Length`, `Connection`,
//!    `Transfer-Encoding`, anything starting `Proxy-`, and also `Upgrade`, `TE`,
//!    `Trailer`, `Keep-Alive` and `Expect`: the host frames the request itself.
//! 7. **Request body at most 4 MiB, response body at most 8 MiB.** A larger
//!    response is an error and nothing of it is passed on.
//! 8. **10 seconds per request** (connect, send and read together).
//! 9. **At most 16 requests per call.**
//! 10. **Nothing is sent while the editor is locked**, and a lock that comes
//!     while a request is in flight drops its answer.
//! 11. **The address must be public.** The name is resolved by the host and
//!     every address it gives must be public: not loopback, private (RFC 1918),
//!     link-local, unique-local, shared (CGNAT), multicast, unspecified,
//!     documentation, benchmarking or reserved. So a declared name cannot be
//!     pointed at the user's own computer or LAN. The address connected to is
//!     one of the addresses checked (no second lookup).
//!
//! The one way to change what the host talks to is a [`Transport`] given to
//! [`Host::with_transport`](crate::Host::with_transport), which exists only
//! with the `test-net` feature (and in this crate's own tests). It is a
//! constructor argument in code, not something a manifest, a setting or the
//! user's files can reach.

use std::collections::BTreeMap;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};

/// The largest request body a plugin may send.
pub const MAX_REQUEST_BODY: usize = 4 << 20;
/// The largest response body handed to a plugin.
pub const MAX_RESPONSE_BODY: usize = 8 << 20;
/// How long one request may take.
pub const REQUEST_TIME: Duration = Duration::from_secs(10);
/// How many requests one call may make.
pub const MAX_REQUESTS_PER_CALL: u32 = 16;
/// The longest URL accepted.
pub const MAX_URL: usize = 8 * 1024;
/// The most request headers, and the longest value of one.
/// Sent with every plugin network call: the release number when the build was
/// given one, else the workspace's.
const USER_AGENT_VERSION: &str = match option_env!("LLANDOW_EDITOR_VERSION") {
    Some(release) => release,
    None => env!("CARGO_PKG_VERSION"),
};

const MAX_HEADERS: usize = 32;
const MAX_HEADER_VALUE: usize = 8 * 1024;

/// What `http_request` returns when it did not return a length. Negative
/// results are errors; each is distinct. `http_response_read` then reads a
/// short text saying why.
pub mod code {
    /// The host or scheme or port is not one the plugin may use.
    pub const NOT_ALLOWED: i32 = -1;
    /// The request is not valid: not JSON of the documented shape, a bad method,
    /// header, body encoding or URL.
    pub const BAD_REQUEST: i32 = -2;
    /// The request could not be completed: no connection, TLS failure,
    /// timeout, or an answer that was not HTTP.
    pub const NETWORK: i32 = -3;
    /// The request body is over 4 MiB, or the response body over 8 MiB.
    pub const TOO_LARGE: i32 = -4;
    /// This call has already made 16 requests.
    pub const LIMIT: i32 = -5;
    /// The name resolved to an address that is not public.
    pub const BLOCKED_ADDRESS: i32 = -6;
}

/// The methods a plugin may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
        }
    }
}

/// A request that has passed every check. A transport only ever sees these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: Method,
    pub url: url::Url,
    /// The host, lower case: equal to one of the plugin's declared hosts.
    pub host: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What came back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    /// Names in lower case. Repeated headers are joined with ", ".
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

/// Why a request was not made or did not finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    /// The name resolved to an address that is not public.
    NotPublic(String),
    /// No connection, TLS failure, timeout, not HTTP.
    Failed(String),
    /// The response body is over [`MAX_RESPONSE_BODY`].
    TooLarge,
}

impl NetError {
    /// The code `http_request` returns for it.
    pub fn code(&self) -> i32 {
        match self {
            NetError::NotPublic(_) => code::BLOCKED_ADDRESS,
            NetError::Failed(_) => code::NETWORK,
            NetError::TooLarge => code::TOO_LARGE,
        }
    }

    pub fn text(&self) -> String {
        match self {
            NetError::NotPublic(s) => s.clone(),
            NetError::Failed(s) => s.clone(),
            NetError::TooLarge => format!("the response is larger than {} MiB", MAX_RESPONSE_BODY >> 20),
        }
    }
}

/// Sends validated requests. The real one is [`SystemTransport`]; tests give the
/// host another (see the module notes).
pub trait Transport: Send + Sync {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, NetError>;
}

/// Why a request was refused before anything was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotAllowed(String),
    Bad(String),
    TooLarge(String),
}

impl Refusal {
    pub fn code(&self) -> i32 {
        match self {
            Refusal::NotAllowed(_) => code::NOT_ALLOWED,
            Refusal::Bad(_) => code::BAD_REQUEST,
            Refusal::TooLarge(_) => code::TOO_LARGE,
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Refusal::NotAllowed(s) | Refusal::Bad(s) | Refusal::TooLarge(s) => s,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestJson {
    method: String,
    url: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    /// Base64.
    #[serde(default)]
    body: Option<String>,
}

fn is_token(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// Headers the host frames itself, or that change how a connection is used.
fn forbidden_header(lower: &str) -> bool {
    matches!(lower, "host" | "content-length" | "connection" | "transfer-encoding" | "upgrade" | "te" | "trailer" | "keep-alive" | "expect")
        || lower.starts_with("proxy-")
}

/// Check the URL: https, a declared host (exactly, ASCII), port 443, no user
/// name. Returns the parsed URL and the host.
pub fn check_url(raw: &str, declared: &[String]) -> Result<(url::Url, String), Refusal> {
    if raw.len() > MAX_URL {
        return Err(Refusal::Bad(format!("the URL is longer than {MAX_URL} bytes")));
    }
    if raw.chars().any(|c| c.is_control() || c == ' ' || c == '\\') {
        return Err(Refusal::Bad("the URL has a space, a control character or a backslash".into()));
    }
    let Some((scheme, rest)) = raw.split_once("://") else {
        return Err(Refusal::Bad("the URL must be of the form https://host/path".into()));
    };
    if !scheme.eq_ignore_ascii_case("https") {
        return Err(Refusal::NotAllowed(format!("only https is allowed, not \"{}\"", scheme.chars().take(16).collect::<String>())));
    }
    // The authority is what the URL says before the first / ? or #. It is read here, as written,
    // before any library normalises it (a library would turn an internationalised name into
    // punycode, and the host must be exactly one that was declared).
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return Err(Refusal::NotAllowed("a URL with a user name or password is not allowed".into()));
    }
    if !authority.is_ascii() {
        return Err(Refusal::NotAllowed("the host name must be plain ASCII (internationalised names are refused)".into()));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if authority.starts_with('[') || host.contains('[') {
        return Err(Refusal::NotAllowed("an IP address is not a declared host".into()));
    }
    match port {
        None | Some("443") => {}
        Some(p) => return Err(Refusal::NotAllowed(format!("only port 443 is allowed, not {}", p.chars().take(8).collect::<String>()))),
    }
    let lower = host.to_ascii_lowercase();
    if !declared.contains(&lower) {
        return Err(Refusal::NotAllowed(format!(
            "\"{}\" is not one of the hosts this plugin declares",
            lower.chars().take(64).collect::<String>()
        )));
    }
    let parsed = url::Url::parse(raw).map_err(|e| Refusal::Bad(format!("the URL is not valid: {e}")))?;
    let consistent = parsed.scheme() == "https"
        && parsed.host_str() == Some(lower.as_str())
        && parsed.port().is_none()
        && parsed.username().is_empty()
        && parsed.password().is_none();
    if !consistent {
        return Err(Refusal::Bad("the URL does not mean what it says; refused".into()));
    }
    Ok((parsed, lower))
}

/// Parse and check one request (the JSON of `http_request`) against the
/// plugin's declared hosts. Nothing is sent here.
pub fn prepare(json: &[u8], declared: &[String]) -> Result<HttpRequest, Refusal> {
    let r: RequestJson =
        serde_json::from_slice(json).map_err(|e| Refusal::Bad(format!("the request is not valid JSON of the documented shape: {e}")))?;
    let method = match r.method.as_str() {
        "GET" => Method::Get,
        "POST" => Method::Post,
        "PUT" => Method::Put,
        "DELETE" => Method::Delete,
        other => {
            return Err(Refusal::Bad(format!(
                "the method must be GET, POST, PUT or DELETE, not \"{}\"",
                other.chars().take(16).collect::<String>()
            )));
        }
    };
    let (url, host) = check_url(&r.url, declared)?;
    if r.headers.len() > MAX_HEADERS {
        return Err(Refusal::Bad(format!("at most {MAX_HEADERS} headers may be sent")));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut headers = Vec::new();
    for (name, value) in &r.headers {
        let lower = name.to_ascii_lowercase();
        if !is_token(name) {
            return Err(Refusal::Bad(format!("\"{}\" is not a valid header name", name.chars().take(40).collect::<String>())));
        }
        if forbidden_header(&lower) {
            return Err(Refusal::Bad(format!("the \"{name}\" header is set by the editor and cannot be sent by a plugin")));
        }
        if !seen.insert(lower) {
            return Err(Refusal::Bad(format!("the \"{name}\" header is given twice")));
        }
        if value.len() > MAX_HEADER_VALUE || value.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f) {
            return Err(Refusal::Bad(format!("the value of the \"{name}\" header is too long or has a control character")));
        }
        headers.push((name.clone(), value.clone()));
    }
    let body = match &r.body {
        None => Vec::new(),
        Some(text) => {
            // Base64 is 4 characters for 3 bytes: refuse before decoding what cannot fit.
            if text.len() > MAX_REQUEST_BODY / 3 * 4 + 8 {
                return Err(Refusal::TooLarge(format!("the request body is larger than {} MiB", MAX_REQUEST_BODY >> 20)));
            }
            let bytes = B64.decode(text.as_bytes()).map_err(|_| Refusal::Bad("the body is not valid base64".into()))?;
            if bytes.len() > MAX_REQUEST_BODY {
                return Err(Refusal::TooLarge(format!("the request body is larger than {} MiB", MAX_REQUEST_BODY >> 20)));
            }
            bytes
        }
    };
    if !body.is_empty() && matches!(method, Method::Get | Method::Delete) {
        return Err(Refusal::Bad(format!("a {} request has no body", method.as_str())));
    }
    Ok(HttpRequest { method, url, host, headers, body })
}

#[derive(Serialize)]
struct ResponseJson<'a> {
    status: u16,
    headers: &'a BTreeMap<String, String>,
    body: String,
}

/// The answer as the plugin gets it: JSON with `status`, `headers` (lower-case
/// names) and `body` (base64).
pub fn encode_response(r: &HttpResponse) -> Vec<u8> {
    serde_json::to_vec(&ResponseJson { status: r.status, headers: &r.headers, body: B64.encode(&r.body) }).expect("response serialises")
}

/// Whether an address is one a plugin's request may go to: a public one.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => public_v6(v6),
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || o[0] == 0
        // 100.64.0.0/10 shared address space (carrier-grade NAT)
        || (o[0] == 100 && (o[1] & 0xC0) == 64)
        // 192.0.0.0/24 IETF protocol assignments
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        // 198.18.0.0/15 benchmarking
        || (o[0] == 198 && (o[1] & 0xFE) == 18)
        // 240.0.0.0/4 reserved
        || o[0] >= 240)
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // IPv4 inside IPv6: the IPv4 rules apply.
    if let Some(v4) = ip.to_ipv4_mapped() {
        return public_v4(v4);
    }
    // 64:ff9b::/96 (NAT64) carries an IPv4 address in the last 32 bits.
    if s[0] == 0x64 && s[1] == 0xff9b && s[2..6].iter().all(|x| *x == 0) {
        return public_v4(Ipv4Addr::new((s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8));
    }
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // fc00::/7 unique local
        || (s[0] & 0xFE00) == 0xFC00
        // fe80::/10 link-local, fec0::/10 site-local (deprecated)
        || (s[0] & 0xFFC0) == 0xFE80
        || (s[0] & 0xFFC0) == 0xFEC0
        // 2001:db8::/32 documentation
        || (s[0] == 0x2001 && s[1] == 0x0db8)
        // 2001::/32 Teredo, 2002::/16 6to4: tunnels that can carry anything
        || (s[0] == 0x2001 && s[1] == 0)
        || s[0] == 0x2002
        // ::/8 reserved (includes IPv4-compatible)
        || (s[0] >> 8) == 0)
}

/// How a name is turned into addresses. The system's resolver in the real
/// transport; a closure in tests.
type Lookup = Arc<dyn Fn(&str, u16) -> std::io::Result<Vec<IpAddr>> + Send + Sync>;

/// Resolves a name and refuses it when any address is not public. Remembers
/// that it did, so the error can say so.
struct PublicOnly {
    lookup: Lookup,
    blocked: Arc<Mutex<Option<String>>>,
    allow_non_public: bool,
}

impl std::fmt::Debug for PublicOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PublicOnly")
    }
}

impl ureq::Resolver for PublicOnly {
    fn resolve(&self, netloc: &str) -> std::io::Result<Vec<SocketAddr>> {
        let (host, port) = netloc.rsplit_once(':').ok_or_else(|| std::io::Error::other("no port"))?;
        let port: u16 = port.parse().map_err(|_| std::io::Error::other("bad port"))?;
        let ips = (self.lookup)(host.trim_matches(['[', ']']), port)?;
        if ips.is_empty() {
            return Err(std::io::Error::other(format!("{host} has no address")));
        }
        if !self.allow_non_public
            && let Some(bad) = ips.iter().find(|ip| !is_public(**ip))
        {
            *self.blocked.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(format!("{host} resolves to {bad}, which is not a public address"));
            return Err(std::io::Error::other("the address is not public"));
        }
        Ok(ips.into_iter().map(|ip| SocketAddr::new(ip, port)).collect())
    }
}

/// The real network: HTTPS over `ureq` (rustls, the bundled web roots), no
/// redirects, one request at a time, every rule of the module notes that a
/// transport can enforce: certificates verified, a public address only, the
/// time, the response size.
pub struct SystemTransport {
    lookup: Lookup,
    time: Duration,
    allow_non_public: bool,
}

impl SystemTransport {
    pub fn new() -> SystemTransport {
        SystemTransport {
            lookup: Arc::new(|host, port| Ok((host, port).to_socket_addrs()?.map(|a| a.ip()).collect())),
            time: REQUEST_TIME,
            allow_non_public: false,
        }
    }

    /// For this crate's tests: another way to resolve, another time limit, and
    /// optionally letting loopback through so a local listener can stand in for
    /// the server. Not reachable from a build given to users.
    #[cfg(any(test, feature = "test-net"))]
    pub fn for_tests(
        lookup: impl Fn(&str, u16) -> std::io::Result<Vec<IpAddr>> + Send + Sync + 'static,
        time: Duration,
        allow_non_public: bool,
    ) -> SystemTransport {
        SystemTransport { lookup: Arc::new(lookup), time, allow_non_public }
    }
}

impl Default for SystemTransport {
    fn default() -> Self {
        Self::new()
    }
}

fn user_agent() -> String {
    format!("LlandowEditor-plugin/{USER_AGENT_VERSION}")
}

impl Transport for SystemTransport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, NetError> {
        let blocked = Arc::new(Mutex::new(None));
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(self.time)
            .user_agent(&user_agent())
            .resolver(PublicOnly { lookup: self.lookup.clone(), blocked: blocked.clone(), allow_non_public: self.allow_non_public })
            .build();
        let mut req = agent.request(request.method.as_str(), request.url.as_str());
        for (n, v) in &request.headers {
            req = req.set(n, v);
        }
        let sent = if request.body.is_empty() && matches!(request.method, Method::Get | Method::Delete) {
            req.call()
        } else {
            req.send_bytes(&request.body)
        };
        let response = match sent {
            Ok(r) => r,
            // An answer with a 4xx or 5xx status is still an answer: the plugin sees it.
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => {
                if let Some(why) = blocked.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    return Err(NetError::NotPublic(why));
                }
                return Err(NetError::Failed(t.to_string().chars().take(300).collect()));
            }
        };
        if response.header("content-length").and_then(|v| v.trim().parse::<u64>().ok()).is_some_and(|n| n > MAX_RESPONSE_BODY as u64) {
            return Err(NetError::TooLarge);
        }
        let status = response.status();
        let mut headers: BTreeMap<String, String> = BTreeMap::new();
        for name in response.headers_names() {
            let all: Vec<&str> = response.all(&name).into_iter().collect();
            headers.insert(name.to_ascii_lowercase(), all.join(", "));
        }
        let mut body = Vec::new();
        response
            .into_reader()
            .take(MAX_RESPONSE_BODY as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|e| NetError::Failed(format!("reading the answer failed: {e}")))?;
        if body.len() > MAX_RESPONSE_BODY {
            return Err(NetError::TooLarge);
        }
        Ok(HttpResponse { status, headers, body })
    }
}

#[cfg(any(test, feature = "test-net"))]
pub mod testing {
    //! Transports for tests (and the fuzzer): no real network.

    use super::*;
    use std::collections::VecDeque;
    use std::io::Write;
    use std::net::TcpStream;

    /// Answers from a script and remembers what it was asked.
    pub struct Canned {
        answers: Mutex<VecDeque<Result<HttpResponse, NetError>>>,
        /// What it was asked, in order.
        pub seen: Mutex<Vec<HttpRequest>>,
        /// Run when a request arrives (a test can lock the host here).
        pub on_request: Mutex<Option<Box<dyn Fn() + Send>>>,
    }

    impl Canned {
        /// A transport that gives these answers in turn, then `200 OK` with an empty body.
        pub fn new(answers: Vec<Result<HttpResponse, NetError>>) -> Arc<Canned> {
            Arc::new(Canned { answers: Mutex::new(answers.into()), seen: Mutex::default(), on_request: Mutex::default() })
        }

        pub fn ok(status: u16, body: &str) -> Result<HttpResponse, NetError> {
            Ok(HttpResponse {
                status,
                headers: BTreeMap::from([("content-type".to_string(), "application/json".to_string())]),
                body: body.as_bytes().to_vec(),
            })
        }

        pub fn count(&self) -> usize {
            self.seen.lock().unwrap_or_else(|e| e.into_inner()).len()
        }
    }

    impl Transport for Canned {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, NetError> {
            self.seen.lock().unwrap_or_else(|e| e.into_inner()).push(request.clone());
            if let Some(f) = self.on_request.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                f();
            }
            self.answers.lock().unwrap_or_else(|e| e.into_inner()).pop_front().unwrap_or_else(|| Canned::ok(200, ""))
        }
    }

    /// Sends the request, in plain HTTP/1.1, to a listener on 127.0.0.1 that
    /// stands in for the declared host. Only for tests: the real transport is
    /// HTTPS, verified, to public addresses.
    pub struct Loopback {
        pub port: u16,
    }

    impl Transport for Loopback {
        fn send(&self, r: &HttpRequest) -> Result<HttpResponse, NetError> {
            let mut s = TcpStream::connect(("127.0.0.1", self.port)).map_err(|e| NetError::Failed(e.to_string()))?;
            s.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let mut head = format!(
                "{} {}{} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n",
                r.method.as_str(),
                r.url.path(),
                r.url.query().map(|q| format!("?{q}")).unwrap_or_default(),
                r.host,
                r.body.len()
            );
            for (n, v) in &r.headers {
                head.push_str(&format!("{n}: {v}\r\n"));
            }
            head.push_str("\r\n");
            s.write_all(head.as_bytes()).and_then(|_| s.write_all(&r.body)).map_err(|e| NetError::Failed(e.to_string()))?;
            let mut raw = Vec::new();
            s.read_to_end(&mut raw).map_err(|e| NetError::Failed(e.to_string()))?;
            let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| NetError::Failed("not an HTTP answer".into()))?;
            let text = String::from_utf8_lossy(&raw[..split]).into_owned();
            let mut lines = text.lines();
            let status: u16 = lines
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| NetError::Failed("not an HTTP answer".into()))?;
            let headers =
                lines.filter_map(|l| l.split_once(':')).map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
            let body = raw[split + 4..].to_vec();
            if body.len() > MAX_RESPONSE_BODY {
                return Err(NetError::TooLarge);
            }
            Ok(HttpResponse { status, headers, body })
        }
    }
}

#[cfg(test)]
mod tests;
