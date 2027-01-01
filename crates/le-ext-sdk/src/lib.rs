//! Write LlandowEditor plugins in Rust (SPEC3 EXT-1…3, Appendix B).
//!
//! This is the guest side of extension interface 1. Build a `cdylib` for
//! `wasm32-unknown-unknown`, put the `.wasm` in a folder with a `plugin.toml`,
//! and put the folder in your plugins folder. A whole plugin:
//!
//! ```ignore
//! use le_ext_sdk::{plugin, Context};
//!
//! fn run(ctx: &Context) -> Result<(), String> {
//!     let first = le_ext_sdk::read_image(0, 16)?;
//!     le_ext_sdk::log(&format!("{} bytes, starting {:02X?}", ctx.file_len, first));
//!     Ok(())
//! }
//!
//! plugin!(run);
//! ```
//!
//! Declare every required capability in `plugin.toml`. Users enable the
//! entire plugin or leave it disabled. Calling an undeclared function
//! stops the plugin. Plugins with an account require sign-in before any
//! command or service runs. The user previews and applies proposed edits.
//!
//! Outside a WebAssembly build the host functions are absent and panic, so a
//! plugin's own logic can still be unit-tested on the build machine if it
//! keeps the host calls at the edges.

use std::collections::BTreeMap;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Re-exported so a plugin can build and read its JSON answers without its own dependency.
pub use serde_json;

/// The extension interface this SDK speaks.
pub const INTERFACE_VERSION: u32 = 1;

/// The revision of the interface this SDK was built against. Put
/// `revision = 7` (or the revision your plugin really needs) in `plugin.toml`;
/// a plugin that needs a higher revision than the editor provides is not run.
/// Revision 3 added services, `input.read` and the `revision` and `service`
/// fields of [`Context`]. Revision 4 added settings, the network (`net`, with
/// `hosts`), sign-in (`[account]`), and the serial number and machine
/// identifier (`install.serial`, `machine.id`): the `settings`, `account`,
/// `install` and `time_unix` fields of [`Context`] and the [`http`] and
/// [`account`] modules. Revision 5 added [`NewMap::rows_reversed`].
/// Revision 6 added ribbon shortcuts, account package delivery and managed connections.
/// Revision 7 added [`NewMap::confidence`].
pub const INTERFACE_REVISION: u32 = 7;

/// The contract version of each kind of service this SDK was built against.
/// A service says which it speaks with `contract = <n>` in `plugin.toml`
/// (default 1); [`ServiceCall::contract`] says which one the editor is using.
pub const CONTRACT_CHECKSUM: u32 = 1;
pub const CONTRACT_IDENTIFY: u32 = 1;
pub const CONTRACT_FILE_CONVERT: u32 = 1;
pub const CONTRACT_MAP_CONVERT: u32 = 1;

/// How a cell is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Storage {
    U8,
    /// 16-bit, high byte first (Motorola).
    U16HiLo,
    /// 16-bit, low byte first (Intel).
    U16LoHi,
    U32HiLo,
    U32LoHi,
    /// IEEE 754 single precision, high byte first.
    F32HiLo,
    F32LoHi,
}

impl Storage {
    pub fn width(self) -> usize {
        match self {
            Storage::U8 => 1,
            Storage::U16HiLo | Storage::U16LoHi => 2,
            _ => 4,
        }
    }
}

/// What the plugin is asked to do, passed to the function given to [`plugin!`].
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Context {
    pub interface: u32,
    /// The command id from `plugin.toml`.
    pub command: String,
    /// The values the user typed for the command's `params`, by id.
    pub params: BTreeMap<String, String>,
    /// Length of the open element in bytes.
    pub file_len: u64,
    /// Where to work, `[start, end)`: the selection, or the whole file.
    pub ranges: Vec<[u64; 2]>,
    /// `ranges` is the user's selection rather than the whole file.
    pub selection: bool,
    /// The cursor's byte offset.
    pub cursor: u64,
    /// Index (into [`maps`]) of the map the cursor is in. Only given when
    /// `maps.read` is granted.
    pub selected_map: Option<u32>,
    /// What identification says about the ECU of the open file. Every field
    /// may be missing; a detector must still work on an unknown file.
    #[serde(default)]
    pub ecu: Ecu,
    /// The revision of the interface the editor provides (1 when an older
    /// editor does not say). A plugin built for several can adapt to it.
    #[serde(default = "first_revision")]
    pub revision: u32,
    /// Set when the editor is calling one of the plugin's services rather than
    /// running a command (`command` is then empty). Match on it in `run`:
    ///
    /// ```ignore
    /// fn run(ctx: &Context) -> Result<(), String> {
    ///     match ctx.service.as_ref().map(|s| (s.id.as_str(), s.op.as_str())) {
    ///         Some(("sum16", "compute")) => compute(ctx),
    ///         Some((id, op)) => Err(format!("no service {id} operation {op}")),
    ///         None => command(ctx),
    ///     }
    /// }
    /// ```
    #[serde(default)]
    pub service: Option<ServiceCall>,
    /// Revision 4: the plugin's settings by id: what the user typed, else the
    /// default, else "". Every declared setting is here, secrets included.
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
    /// Revision 4: the session the plugin's sign-in gave, when signed in.
    #[serde(default)]
    pub account: Option<AccountSession>,
    /// Revision 4: with `install.serial` and/or `machine.id` granted.
    #[serde(default)]
    pub install: Option<Install>,
    /// Revision 4: the time, seconds since 1970, given when `net` is granted.
    #[serde(default)]
    pub time_unix: Option<u64>,
}

/// The session a plugin's sign-in handed back, as given back to it. Keep it
/// out of logs: the editor never shows it, and neither should a plugin.
#[derive(Clone, PartialEq, Deserialize)]
pub struct AccountSession {
    pub session: String,
    pub name: String,
}

impl std::fmt::Debug for AccountSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccountSession(..)")
    }
}

/// Installation details limited to capabilities declared by the enabled plugin.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Install {
    /// This installation's serial number (`install.serial`).
    #[serde(default)]
    pub serial: Option<String>,
    /// An identifier of this computer, different for every plugin
    /// (`machine.id`). `None` when the system gives none.
    #[serde(default)]
    pub machine: Option<String>,
}

fn first_revision() -> u32 {
    1
}

/// Which service the editor is calling, and how. The answer goes back through
/// [`set_result`] (and, for a file converter, [`write_output`]).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ServiceCall {
    /// The service's id in `plugin.toml`.
    pub id: String,
    /// `checksum`, `identify`, `file-convert` or `map-convert`.
    pub kind: String,
    /// The contract version of the kind the editor is using.
    #[serde(default = "first_revision")]
    pub contract: u32,
    /// `compute`, `correct`, `identify`, `recognises` or `convert`.
    pub op: String,
    /// The op's arguments (see `docs/PLUGINS.md`).
    #[serde(default)]
    pub args: serde_json::Value,
}

impl ServiceCall {
    /// A text argument, such as `file_name`.
    pub fn arg_str(&self, name: &str) -> Option<&str> {
        self.args.get(name).and_then(|v| v.as_str())
    }

    /// The checksum block of a `compute` or `correct` call.
    pub fn block(&self) -> Result<Block, String> {
        let v = self.args.get("block").ok_or("the call has no block")?;
        serde_json::from_value(v.clone()).map_err(|e| format!("block: {e}"))
    }

    /// The value to correct, of a `correct` call.
    pub fn storage(&self) -> Result<Vec<u8>, String> {
        from_hex(self.arg_str("storage").ok_or("the call has no storage")?)
    }
}

/// A byte range of a checksum block, end exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct Span {
    pub start: u64,
    pub end: u64,
}

/// Where a checksum is kept.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockStorage {
    /// Byte offset in the element.
    pub offset: u64,
    /// "big" or "little", for the stored value.
    #[serde(default)]
    pub order: String,
    #[serde(default)]
    pub with_complement: bool,
}

/// A checksum block as the editor keeps it (`checksums.json`). Fields the
/// plugin does not use stay in `algorithm` and `rest`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub element_id: String,
    /// The algorithm as written in the block; for a plugin's routine
    /// `{"kind": "routine", "id": "...", "params": ...}`.
    #[serde(default)]
    pub algorithm: serde_json::Value,
    /// The covered ranges, in the order they are fed to the algorithm.
    pub ranges: Vec<Span>,
    pub storage: BlockStorage,
    #[serde(default)]
    pub needs_original: bool,
}

/// Lower-case hex, two digits a byte.
pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Strict: an even number of hex digits.
pub fn from_hex(text: &str) -> Result<Vec<u8>, String> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return Err("hex text needs an even number of hex digits".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| "hex text has a character that is not a hex digit".to_string()))
        .collect()
}

/// What identification says about the ECU (from the project's details).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Ecu {
    /// "Bosch", "Siemens", …
    #[serde(default)]
    pub maker: Option<String>,
    /// The ECU model or family: "EDC16C34", "ME7.5", …
    #[serde(default)]
    pub model: Option<String>,
    /// The processor: "TC1796", "C167", "MPC5554", …
    #[serde(default)]
    pub processor: Option<String>,
    /// "big" (Motorola, HiLo) or "little" (Intel, LoHi).
    #[serde(default)]
    pub byte_order: Option<String>,
}

impl Ecu {
    /// `Some(true)` for big-endian (HiLo), `Some(false)` for little-endian
    /// (LoHi), `None` when the byte order is not known.
    pub fn big_endian(&self) -> Option<bool> {
        match self.byte_order.as_deref() {
            Some("big") => Some(true),
            Some("little") => Some(false),
            _ => None,
        }
    }
}

impl Context {
    /// The value of a setting (see `[[settings]]` in `plugin.toml`), `""` when
    /// it is not set and has no default, `None` when the plugin declares no such setting.
    pub fn setting(&self, id: &str) -> Option<&str> {
        self.settings.get(id).map(String::as_str)
    }

    /// The installation's serial number, when `install.serial` is granted.
    pub fn serial(&self) -> Option<&str> {
        self.install.as_ref().and_then(|i| i.serial.as_deref())
    }

    /// The identifier of this computer for this plugin, when `machine.id` is
    /// granted and the system gives one.
    pub fn machine_id(&self) -> Option<&str> {
        self.install.as_ref().and_then(|i| i.machine.as_deref())
    }

    /// When the editor is calling one of the account operations of `[account]`,
    /// its name (`sign_in`, `sign_in_poll`, `sign_out` or `status`) and arguments.
    pub fn account_op(&self) -> Option<(&str, &serde_json::Value)> {
        self.service.as_ref().filter(|s| s.id == "$account").map(|s| (s.op.as_str(), &s.args))
    }

    /// A parameter parsed as `T`, or `default` when it is empty or absent.
    pub fn param<T: FromStr>(&self, id: &str, default: T) -> Result<T, String> {
        match self.params.get(id).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            None => Ok(default),
            Some(s) => s.parse().map_err(|_| format!("\"{s}\" is not a valid value for {id}")),
        }
    }
}

/// One map definition of the open element.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct MapInfo {
    pub index: u32,
    pub pack: String,
    pub pack_name: String,
    pub id: String,
    pub name: String,
    pub symbol: String,
    pub unit: String,
    pub address: u64,
    pub columns: u32,
    pub rows: u32,
    pub storage: Storage,
    pub signed: bool,
    pub factor: f64,
    pub offset: f64,
}

impl MapInfo {
    pub fn cells(&self) -> usize {
        self.columns as usize * self.rows as usize
    }
}

/// A map definition to propose.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NewMap {
    pub name: String,
    pub address: u64,
    pub columns: u32,
    pub rows: u32,
    pub storage: Storage,
    pub signed: bool,
    pub factor: f64,
    pub offset: f64,
    pub unit: String,
    pub symbol: String,
    pub description: String,
    /// `/`-separated folder in the plugin's pack; empty for the top.
    pub folder: String,
    /// Breakpoints across the columns, read from the file; `None` numbers
    /// them 0, 1, 2, …
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x_axis: Option<NewAxis>,
    /// Breakpoints down the rows, read from the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y_axis: Option<NewAxis>,
    /// The values are stored a column at a time (down the rows first), as
    /// Bosch EDC17 keeps its tables.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub column_major: bool,
    /// The first stored row belongs to the final Y breakpoint. The axis
    /// stays in its original order. Declare `revision = 5` when using this.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rows_reversed: bool,
    /// How sure the detector is that a map of this shape is stored here: a
    /// whole number from 0 to 100. It says nothing about a name or a unit.
    /// `None` is shown as "unscored". An editor before revision 7 refuses a
    /// proposal that carries it: set it only when `Context::revision` is 7
    /// or more, or declare `revision = 7`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<u8>,
}

/// An axis read from the file: one breakpoint per column (X) or row (Y),
/// stored one after another from `address`. It must not lie in the map's
/// own values.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NewAxis {
    pub address: u64,
    pub storage: Storage,
    pub signed: bool,
    pub factor: f64,
    pub offset: f64,
    pub name: String,
    pub unit: String,
}

impl NewAxis {
    /// Raw breakpoints from `address`, no conversion.
    pub fn at(address: u64, storage: Storage) -> NewAxis {
        NewAxis { address, storage, signed: false, factor: 1.0, offset: 0.0, name: String::new(), unit: String::new() }
    }
}

impl NewMap {
    /// A map with no conversion and no folder.
    pub fn new(name: impl Into<String>, address: u64, columns: u32, rows: u32, storage: Storage) -> NewMap {
        NewMap {
            name: name.into(),
            address,
            columns,
            rows,
            storage,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            unit: String::new(),
            symbol: String::new(),
            description: String::new(),
            folder: String::new(),
            x_axis: None,
            y_axis: None,
            column_major: false,
            rows_reversed: false,
            confidence: None,
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod sys {
    #[link(wasm_import_module = "lt_ext_v1")]
    unsafe extern "C" {
        pub fn fail(ptr: *const u8, len: i32);
        pub fn image_len() -> i64;
        pub fn image_read(offset: i64, dst: *mut u8, len: i32) -> i32;
        pub fn original_read(offset: i64, dst: *mut u8, len: i32) -> i32;
        pub fn maps_json(dst: *mut u8, cap: i32) -> i32;
        pub fn map_values(index: i32, dst: *mut f64, cap: i32) -> i32;
        pub fn propose_bytes(offset: i64, src: *const u8, len: i32) -> i32;
        pub fn propose_map_values(index: i32, src: *const f64, count: i32) -> i32;
        pub fn propose_map(src: *const u8, len: i32) -> i32;
        pub fn log(src: *const u8, len: i32);
        pub fn input_len() -> i64;
        pub fn input_read(offset: i64, dst: *mut u8, len: i32) -> i32;
        pub fn result(src: *const u8, len: i32) -> i32;
        pub fn output_write(src: *const u8, len: i32) -> i64;
        pub fn http_request(src: *const u8, len: i32) -> i32;
        pub fn http_response_read(offset: i64, dst: *mut u8, len: i32) -> i32;
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::missing_safety_doc)]
mod sys {
    fn absent() -> ! {
        panic!("le-ext-sdk host functions exist only inside the LlandowEditor plugin host (build for wasm32-unknown-unknown)")
    }
    pub unsafe fn fail(_: *const u8, _: i32) {
        absent()
    }
    pub unsafe fn image_len() -> i64 {
        absent()
    }
    pub unsafe fn image_read(_: i64, _: *mut u8, _: i32) -> i32 {
        absent()
    }
    pub unsafe fn original_read(_: i64, _: *mut u8, _: i32) -> i32 {
        absent()
    }
    pub unsafe fn maps_json(_: *mut u8, _: i32) -> i32 {
        absent()
    }
    pub unsafe fn map_values(_: i32, _: *mut f64, _: i32) -> i32 {
        absent()
    }
    pub unsafe fn propose_bytes(_: i64, _: *const u8, _: i32) -> i32 {
        absent()
    }
    pub unsafe fn propose_map_values(_: i32, _: *const f64, _: i32) -> i32 {
        absent()
    }
    pub unsafe fn propose_map(_: *const u8, _: i32) -> i32 {
        absent()
    }
    pub unsafe fn log(_: *const u8, _: i32) {
        absent()
    }
    pub unsafe fn input_len() -> i64 {
        absent()
    }
    pub unsafe fn input_read(_: i64, _: *mut u8, _: i32) -> i32 {
        absent()
    }
    pub unsafe fn result(_: *const u8, _: i32) -> i32 {
        absent()
    }
    pub unsafe fn output_write(_: *const u8, _: i32) -> i64 {
        absent()
    }
    pub unsafe fn http_request(_: *const u8, _: i32) -> i32 {
        absent()
    }
    pub unsafe fn http_response_read(_: i64, _: *mut u8, _: i32) -> i32 {
        absent()
    }
}

/// The network, for a plugin with the `net` capability and `hosts` in `plugin.toml`.
///
/// The editor sends only HTTPS to port 443 of a declared host, verifies the
/// certificate, follows no redirects (a 3xx is handed back to you), refuses
/// the `Host`, `Content-Length`, `Connection`, `Proxy-*` and `Transfer-Encoding`
/// headers, takes a request body of at most 4 MiB, gives a response body of at
/// most 8 MiB, stops a request after 10 seconds and allows 16 requests per
/// call. A status of 400 or more is an answer like any other: look at
/// [`Response::status`].
pub mod http {
    use super::{b64_decode, b64_encode, sys};
    use serde::Deserialize;
    use std::collections::BTreeMap;

    /// The most a request body may be, and a response body.
    pub const MAX_REQUEST_BODY: usize = 4 << 20;
    pub const MAX_RESPONSE_BODY: usize = 8 << 20;

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Request {
        /// `GET`, `POST`, `PUT` or `DELETE`.
        pub method: &'static str,
        pub url: String,
        pub headers: BTreeMap<String, String>,
        pub body: Vec<u8>,
    }

    impl Request {
        pub fn get(url: impl Into<String>) -> Request {
            Request { method: "GET", url: url.into(), headers: BTreeMap::new(), body: Vec::new() }
        }

        pub fn post(url: impl Into<String>, body: Vec<u8>) -> Request {
            Request { method: "POST", url: url.into(), headers: BTreeMap::new(), body }
        }

        /// A POST of a JSON value.
        pub fn post_json<T: serde::Serialize>(url: impl Into<String>, value: &T) -> Result<Request, String> {
            let body = serde_json::to_vec(value).map_err(|e| e.to_string())?;
            Ok(Request::post(url, body).header("Content-Type", "application/json"))
        }

        pub fn header(mut self, name: &str, value: impl Into<String>) -> Request {
            self.headers.insert(name.to_string(), value.into());
            self
        }

        /// `Authorization: Bearer <token>`.
        pub fn bearer(self, token: &str) -> Request {
            self.header("Authorization", format!("Bearer {token}"))
        }

        /// The request as the editor reads it.
        pub fn to_json(&self) -> Vec<u8> {
            let mut v = serde_json::json!({ "method": self.method, "url": self.url, "headers": self.headers });
            if !self.body.is_empty() {
                v["body"] = serde_json::Value::String(b64_encode(&self.body));
            }
            serde_json::to_vec(&v).expect("a request serialises")
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Response {
        pub status: u16,
        /// Names in lower case.
        pub headers: BTreeMap<String, String>,
        pub body: Vec<u8>,
    }

    impl Response {
        pub fn ok(&self) -> bool {
            (200..300).contains(&self.status)
        }

        pub fn text(&self) -> String {
            String::from_utf8_lossy(&self.body).into_owned()
        }

        pub fn json<T: for<'de> Deserialize<'de>>(&self) -> Result<T, String> {
            serde_json::from_slice(&self.body).map_err(|e| format!("the answer is not the JSON expected: {e}"))
        }
    }

    /// Why a request did not give an answer. Each has its own code in the
    /// interface (-1 to -6); the text is the editor's reason.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Error {
        /// -1: not https, not port 443, or not a declared host.
        NotAllowed(String),
        /// -2: the request is not valid.
        BadRequest(String),
        /// -3: no connection, a certificate that does not verify, or a timeout.
        Network(String),
        /// -4: the request or the response is over its limit.
        TooLarge(String),
        /// -5: the call has made 16 requests already.
        LimitReached(String),
        /// -6: the name leads to an address that is not public.
        BlockedAddress(String),
        /// Any other result.
        Other(i32, String),
    }

    impl std::fmt::Display for Error {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Error::NotAllowed(t)
                | Error::BadRequest(t)
                | Error::Network(t)
                | Error::TooLarge(t)
                | Error::LimitReached(t)
                | Error::BlockedAddress(t)
                | Error::Other(_, t) => f.write_str(t),
            }
        }
    }

    impl From<Error> for String {
        fn from(e: Error) -> String {
            e.to_string()
        }
    }

    impl Error {
        pub fn from_code(code: i32, text: String) -> Error {
            match code {
                -1 => Error::NotAllowed(text),
                -2 => Error::BadRequest(text),
                -3 => Error::Network(text),
                -4 => Error::TooLarge(text),
                -5 => Error::LimitReached(text),
                -6 => Error::BlockedAddress(text),
                other => Error::Other(other, text),
            }
        }
    }

    #[derive(Deserialize)]
    struct ResponseJson {
        status: u16,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        #[serde(default)]
        body: String,
    }

    /// Read the editor's answer to a request.
    pub fn decode_response(json: &[u8]) -> Result<Response, String> {
        let r: ResponseJson = serde_json::from_slice(json).map_err(|e| format!("the editor's answer is not valid: {e}"))?;
        Ok(Response { status: r.status, headers: r.headers, body: b64_decode(&r.body)? })
    }

    fn read_all(len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let want = (len - out.len()).min(1 << 20);
            let mut buf = vec![0u8; want];
            let n = unsafe { sys::http_response_read(out.len() as i64, buf.as_mut_ptr(), want as i32) };
            if n <= 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
        out
    }

    /// Send a request and wait for the answer. Needs `net`.
    pub fn send(request: &Request) -> Result<Response, Error> {
        let json = request.to_json();
        let n = unsafe { sys::http_request(json.as_ptr(), json.len() as i32) };
        if n < 0 {
            let text = String::from_utf8_lossy(&read_all(512)).into_owned();
            return Err(Error::from_code(n, text));
        }
        decode_response(&read_all(n as usize)).map_err(|e| Error::Other(0, e))
    }
}

/// The answers of the account operations (`sign_in`, `sign_in_poll`,
/// `sign_out`, `status`, `packages` and `download`), for a plugin with `[account]` in `plugin.toml`.
///
/// Match on [`Context::account_op`] in `run` and answer with [`set_result_json`]:
///
/// ```ignore
/// match ctx.account_op() {
///     Some(("sign_in", args)) => set_result_json(&account::signed_in("session text", "Dai", None)),
///     Some(("status", _)) => set_result_json(&account::status(account::State::Ready, "")),
///     _ => command(ctx),
/// }
/// ```
pub mod account {
    use serde_json::{Value, json};

    /// A plugin available from this account. The hexadecimal SHA-256 covers
    /// the entire .ltplugin archive, including its ZIP headers.
    #[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Offer {
        pub id: String,
        pub name: String,
        pub version: String,
        pub sha256: String,
    }

    /// Answer a user-initiated `packages` call. Requires `delivery = true`
    /// under `[account]` and a current session. Return at most 128 offers.
    pub fn packages(offers: &[Offer]) -> Value {
        json!({ "packages": offers })
    }

    /// Answer `download` with the exact archive offered for the requested ID.
    /// The editor checks the digest and presents it for review before installing.
    pub fn download(package: &[u8]) -> Value {
        json!({ "package": super::b64_encode(package) })
    }

    /// Signed in. `session` (at most 16 KiB) is kept by the editor in the
    /// system's credential store and given back in `Context::account`.
    /// `expires_unix` is when it stops being good.
    pub fn signed_in(session: &str, account_name: &str, expires_unix: Option<u64>) -> Value {
        json!({ "state": "signed_in", "session": session, "account": account_name, "expires_unix": expires_unix })
    }

    /// The user has to finish elsewhere. `open_url` must be https on a declared
    /// host; the editor opens it only when the user pressed Sign in. The editor
    /// calls `sign_in_poll` with `resume` every `poll_seconds` (held between 2 and 30).
    pub fn pending(open_url: Option<&str>, user_code: Option<&str>, poll_seconds: u32, resume: &str) -> Value {
        json!({ "state": "pending", "open_url": open_url, "user_code": user_code, "poll_seconds": poll_seconds, "resume": resume })
    }

    /// It did not work; `message` is shown to the user.
    pub fn failed(message: &str) -> Value {
        json!({ "state": "failed", "message": message })
    }

    /// What a `status` call answers.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum State {
        Ready,
        NeedsSignIn,
        NeedsConfiguration,
        Unavailable,
    }

    pub fn status(state: State, message: &str) -> Value {
        let name = match state {
            State::Ready => "ready",
            State::NeedsSignIn => "needs_sign_in",
            State::NeedsConfiguration => "needs_configuration",
            State::Unavailable => "unavailable",
        };
        json!({ "state": name, "message": message })
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[doc(hidden)]
pub fn b64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

#[doc(hidden)]
pub fn b64_decode(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in text.bytes().take_while(|b| *b != b'=') {
        let v = B64.iter().position(|c| *c == b).ok_or("the body is not valid base64")? as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

/// Length of the open element. Needs `image.read`.
pub fn image_len() -> u64 {
    unsafe { sys::image_len() as u64 }
}

fn read(original: bool, offset: u64, len: usize) -> Result<Vec<u8>, String> {
    let len = len.min(i32::MAX as usize);
    let mut buf = vec![0u8; len];
    let n = unsafe {
        if original {
            sys::original_read(offset as i64, buf.as_mut_ptr(), len as i32)
        } else {
            sys::image_read(offset as i64, buf.as_mut_ptr(), len as i32)
        }
    };
    if n < 0 {
        return Err(format!("offset {offset:X}h is past the end of the file"));
    }
    buf.truncate(n as usize);
    Ok(buf)
}

/// Up to `len` bytes of the open element as they are now, from `offset`
/// (fewer at the end of the file). Needs `image.read`.
pub fn read_image(offset: u64, len: usize) -> Result<Vec<u8>, String> {
    read(false, offset, len)
}

/// The same from the original. Needs `image.read`.
pub fn read_original(offset: u64, len: usize) -> Result<Vec<u8>, String> {
    read(true, offset, len)
}

/// The map definitions of the open element. Needs `maps.read`.
pub fn maps() -> Result<Vec<MapInfo>, String> {
    let need = unsafe { sys::maps_json(std::ptr::null_mut(), 0) };
    let mut buf = vec![0u8; need.max(0) as usize];
    let n = unsafe { sys::maps_json(buf.as_mut_ptr(), buf.len() as i32) };
    buf.truncate(n.max(0) as usize);
    serde_json::from_slice(&buf).map_err(|e| format!("map list: {e}"))
}

/// A map's shown values, row by row. Needs `maps.read`.
pub fn map_values(index: u32) -> Result<Vec<f64>, String> {
    let need = unsafe { sys::map_values(index as i32, std::ptr::null_mut(), 0) };
    if need < 0 {
        return Err(format!("there is no map {index}"));
    }
    let mut buf = vec![0f64; need as usize];
    unsafe { sys::map_values(index as i32, buf.as_mut_ptr(), buf.len() as i32) };
    Ok(buf)
}

/// Propose these exact bytes at `offset`. Needs `edits.propose`.
pub fn propose_bytes(offset: u64, bytes: &[u8]) -> Result<(), String> {
    match unsafe { sys::propose_bytes(offset as i64, bytes.as_ptr(), bytes.len() as i32) } {
        0 => Ok(()),
        _ => Err(format!("{} bytes at {offset:X}h run past the end of the file", bytes.len())),
    }
}

/// Propose new shown values for every cell of a map, row by row; `f64::NAN`
/// leaves a cell as it is. They are rounded and clamped as typed values are.
/// Needs `edits.propose`.
pub fn propose_map_values(index: u32, values: &[f64]) -> Result<(), String> {
    match unsafe { sys::propose_map_values(index as i32, values.as_ptr(), values.len() as i32) } {
        0 => Ok(()),
        _ => Err(format!("map {index} does not exist or does not have {} cells", values.len())),
    }
}

/// Propose a map definition. Needs `maps.propose`.
pub fn propose_map(map: &NewMap) -> Result<(), String> {
    let json = serde_json::to_vec(map).map_err(|e| e.to_string())?;
    match unsafe { sys::propose_map(json.as_ptr(), json.len() as i32) } {
        0 => Ok(()),
        _ => Err(format!("the host did not accept the map \"{}\"", map.name)),
    }
}

/// Write a line to the plugin console. Needs `log`.
pub fn log(line: &str) {
    unsafe { sys::log(line.as_ptr(), line.len() as i32) }
}

/// Length of the file a converter service is handed (0 outside a converter
/// call). Needs `input.read`.
pub fn input_len() -> u64 {
    unsafe { sys::input_len().max(0) as u64 }
}

/// Up to `len` bytes of the file being converted, from `offset` (fewer at the
/// end). Needs `input.read`.
pub fn read_input(offset: u64, len: usize) -> Result<Vec<u8>, String> {
    let len = len.min(i32::MAX as usize);
    let mut buf = vec![0u8; len];
    let n = unsafe { sys::input_read(offset as i64, buf.as_mut_ptr(), len as i32) };
    if n < 0 {
        return Err(format!("offset {offset:X}h is past the end of the input"));
    }
    buf.truncate(n as usize);
    Ok(buf)
}

/// The whole file being converted. Needs `input.read`.
pub fn read_all_input() -> Result<Vec<u8>, String> {
    let total = input_len() as usize;
    let mut out = Vec::with_capacity(total);
    while out.len() < total {
        let chunk = read_input(out.len() as u64, (total - out.len()).min(1 << 20))?;
        if chunk.is_empty() {
            break;
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// The service's answer. A second call replaces the first. Counts against the
/// output cap. Only works inside a service call.
pub fn set_result(bytes: &[u8]) -> Result<(), String> {
    match unsafe { sys::result(bytes.as_ptr(), bytes.len() as i32) } {
        0 => Ok(()),
        _ => Err("result only works inside a service call".into()),
    }
}

/// The answer as JSON.
pub fn set_result_json<T: Serialize>(value: &T) -> Result<(), String> {
    set_result(&serde_json::to_vec(value).map_err(|e| e.to_string())?)
}

/// Append bytes to the output blob of a file-convert call. Returns the offset
/// they were written at, which the answer's `offset` fields refer to.
pub fn write_output(bytes: &[u8]) -> Result<u64, String> {
    match unsafe { sys::output_write(bytes.as_ptr(), bytes.len() as i32) } {
        n if n >= 0 => Ok(n as u64),
        _ => Err("write_output only works inside a file-convert call".into()),
    }
}

#[doc(hidden)]
pub fn __alloc(len: i32) -> i32 {
    let mut v = Vec::<u8>::with_capacity(len.max(0) as usize);
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p as usize as i32
}

#[doc(hidden)]
pub fn __run(ptr: i32, len: i32, f: fn(&Context) -> Result<(), String>) -> i32 {
    let len = len.max(0) as usize;
    // Safety: the host wrote `len` bytes into the buffer `__alloc(len)` gave it.
    let bytes = unsafe { Vec::from_raw_parts(ptr as usize as *mut u8, len, len) };
    let result = serde_json::from_slice::<Context>(&bytes).map_err(|e| format!("context: {e}")).and_then(|ctx| f(&ctx));
    match result {
        Ok(()) => 0,
        Err(e) => {
            unsafe { sys::fail(e.as_ptr(), e.len() as i32) };
            1
        }
    }
}

/// Export a plugin's entry points. `$run` is `fn(&Context) -> Result<(), String>`;
/// an `Err` is shown to the user.
#[macro_export]
macro_rules! plugin {
    ($run:path) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn lt_ext_version() -> i32 {
            $crate::INTERFACE_VERSION as i32
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn lt_alloc(len: i32) -> i32 {
            $crate::__alloc(len)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn lt_run(ptr: i32, len: i32) -> i32 {
            $crate::__run(ptr, len, $run)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_and_params_parse() {
        let ctx: Context = serde_json::from_str(
            r#"{"interface":1,"command":"go","params":{"n":" 32 ","bad":"x"},"file_len":10,"ranges":[[0,10]],"selection":false,"cursor":0,"selected_map":null}"#,
        )
        .unwrap();
        assert_eq!(ctx.param("n", 4u64), Ok(32));
        assert_eq!(ctx.param("missing", 4u64), Ok(4));
        assert!(ctx.param("bad", 4u64).is_err());
    }

    #[test]
    fn the_ecu_block_is_optional_and_read_when_given() {
        let without: Context = serde_json::from_str(r#"{"interface":1,"command":"go","params":{},"file_len":10,"ranges":[[0,10]],"selection":false,"cursor":0,"selected_map":null}"#).unwrap();
        assert_eq!(without.ecu, Ecu::default());
        assert_eq!(without.ecu.big_endian(), None);
        let with: Context = serde_json::from_str(
            r#"{"interface":1,"command":"go","params":{},"file_len":10,"ranges":[[0,10]],"selection":false,"cursor":0,"selected_map":null,"ecu":{"maker":"Bosch","processor":"MPC5554","byte_order":"big"}}"#,
        )
        .unwrap();
        assert_eq!(with.ecu.maker.as_deref(), Some("Bosch"));
        assert_eq!(with.ecu.big_endian(), Some(true));
    }

    #[test]
    fn the_revision_and_the_service_call_are_read_and_old_contexts_still_parse() {
        let old: Context = serde_json::from_str(r#"{"interface":1,"command":"go","params":{},"file_len":10,"ranges":[[0,10]],"selection":false,"cursor":0,"selected_map":null}"#).unwrap();
        assert_eq!((old.revision, old.service), (1, None), "a missing revision means 1");
        let ctx: Context = serde_json::from_str(
            r#"{"interface":1,"revision":3,"command":"","params":{},"file_len":4,"ranges":[[0,4]],"selection":false,"cursor":0,"selected_map":null,
            "service":{"id":"sum","kind":"checksum","contract":1,"op":"compute","args":{"block":{"id":"b","name":"B","ranges":[{"start":0,"end":2}],"storage":{"offset":2,"order":"big"},"algorithm":{"kind":"routine","id":"x"}}}}}"#,
        )
        .unwrap();
        assert_eq!((ctx.revision, INTERFACE_REVISION), (3, 7));
        let call = ctx.service.unwrap();
        assert_eq!((call.id.as_str(), call.op.as_str(), call.contract), ("sum", "compute", 1));
        let block = call.block().unwrap();
        assert_eq!((block.ranges[0], block.storage.offset, block.storage.order.as_str()), (Span { start: 0, end: 2 }, 2, "big"));
    }

    #[test]
    fn revision_4_context_fields_are_read_and_absent_in_older_contexts() {
        let ctx: Context = serde_json::from_str(
            r#"{"interface":1,"revision":4,"command":"go","params":{},"file_len":0,"ranges":[],"selection":false,"cursor":0,"selected_map":null,
            "settings":{"region":"eu","token":""},"account":{"session":"SECRET","name":"Dai"},"install":{"serial":"LE-AAAAA-BBBBB-CCCCC-DDDDD","machine":null},"time_unix":1800000000,
            "service":{"id":"$account","kind":"account","contract":1,"op":"status","args":{}}}"#,
        )
        .unwrap();
        assert_eq!((ctx.setting("region"), ctx.setting("token"), ctx.setting("nope")), (Some("eu"), Some(""), None));
        assert_eq!((ctx.serial(), ctx.machine_id(), ctx.time_unix), (Some("LE-AAAAA-BBBBB-CCCCC-DDDDD"), None, Some(1_800_000_000)));
        assert_eq!(ctx.account_op().map(|(op, _)| op), Some("status"));
        assert!(!format!("{:?}", ctx.account).contains("SECRET"), "the session is not printed");
        let old: Context = serde_json::from_str(r#"{"interface":1,"command":"go","params":{},"file_len":10,"ranges":[[0,10]],"selection":false,"cursor":0,"selected_map":null}"#).unwrap();
        assert!(
            old.settings.is_empty()
                && old.account.is_none()
                && old.install.is_none()
                && old.time_unix.is_none()
                && old.account_op().is_none()
        );
    }

    #[test]
    fn requests_are_written_and_responses_read_as_the_editor_documents() {
        let r = http::Request::post_json("https://api.example.com/x", &serde_json::json!({ "a": 1 })).unwrap().bearer("tok");
        let v: serde_json::Value = serde_json::from_slice(&r.to_json()).unwrap();
        assert_eq!((v["method"].as_str(), v["url"].as_str()), (Some("POST"), Some("https://api.example.com/x")));
        assert_eq!(v["headers"]["Authorization"], "Bearer tok");
        assert_eq!(b64_decode(v["body"].as_str().unwrap()).unwrap(), br#"{"a":1}"#);
        assert!(serde_json::from_slice::<serde_json::Value>(&http::Request::get("https://h/").to_json()).unwrap().get("body").is_none());
        let resp = http::decode_response(br#"{"status":404,"headers":{"x":"y"},"body":"bm9wZQ=="}"#).unwrap();
        assert_eq!((resp.status, resp.ok(), resp.text().as_str()), (404, false, "nope"));
        assert!(http::decode_response(b"junk").is_err());
        assert_eq!(http::Error::from_code(-6, "t".into()), http::Error::BlockedAddress("t".into()));
        assert!(matches!(http::Error::from_code(-9, "t".into()), http::Error::Other(-9, _)));
    }

    #[test]
    fn base64_matches_the_standard() {
        for (raw, text) in
            [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")]
        {
            assert_eq!(b64_encode(raw.as_bytes()), text);
            assert_eq!(b64_decode(text).unwrap(), raw.as_bytes());
        }
        assert!(b64_decode("a*b").is_err());
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(b64_decode(&b64_encode(&all)).unwrap(), all);
    }

    #[test]
    fn delivery_answers_have_the_documented_shapes() {
        let offer = account::Offer { id: "maps".into(), name: "Maps".into(), version: "1".into(), sha256: "3f".repeat(32) };
        let answer = account::packages(std::slice::from_ref(&offer));
        assert_eq!(answer["packages"][0]["sha256"], offer.sha256);
        assert_eq!(serde_json::from_value::<Vec<account::Offer>>(answer["packages"].clone()).unwrap(), [offer]);
        assert_eq!(account::download(b"PK\x03\x04"), serde_json::json!({ "package": "UEsDBA==" }));
    }

    #[test]
    fn account_answers_have_the_documented_shapes() {
        assert_eq!(
            account::signed_in("s", "Dai", Some(5)),
            serde_json::json!({ "state": "signed_in", "session": "s", "account": "Dai", "expires_unix": 5 })
        );
        assert_eq!(account::pending(Some("https://h/x"), None, 5, "r")["state"], "pending");
        assert_eq!(account::failed("no")["message"], "no");
        assert_eq!(account::status(account::State::NeedsSignIn, "m")["state"], "needs_sign_in");
    }

    #[test]
    fn hex_round_trips_and_is_strict() {
        assert_eq!(from_hex(&to_hex(&[0, 0xAB, 0xFF])).unwrap(), vec![0, 0xAB, 0xFF]);
        assert!(from_hex("abc").is_err() && from_hex("zz").is_err());
    }

    #[test]
    fn a_map_without_axes_sends_no_axis_fields() {
        let plain = serde_json::to_value(NewMap::new("M", 0x10, 2, 1, Storage::U8)).unwrap();
        assert!(plain.get("x_axis").is_none() && plain.get("y_axis").is_none());
        let mut m = NewMap::new("M", 0x10, 2, 1, Storage::U8);
        m.x_axis = Some(NewAxis::at(0x8, Storage::U16LoHi));
        let v = serde_json::to_value(m).unwrap();
        assert_eq!(v["x_axis"]["address"], 8);
        assert_eq!(v["x_axis"]["storage"], "u16LoHi");
    }

    #[test]
    fn stored_row_order_is_omitted_for_older_hosts_unless_requested() {
        let mut map = NewMap::new("Reversed rows", 0x20, 2, 3, Storage::U16HiLo);
        assert!(!map.rows_reversed);
        assert!(serde_json::to_value(&map).unwrap().get("rows_reversed").is_none());
        map.rows_reversed = true;
        let v = serde_json::to_value(map).unwrap();
        assert_eq!(v["rows_reversed"], true);
        assert!(v.get("column_major").is_none());
    }

    #[test]
    fn a_map_without_a_confidence_sends_the_same_bytes_as_before_revision_7() {
        let mut map = NewMap::new("M", 0x10, 2, 1, Storage::U8);
        // Every byte an SDK 0.0.2 plugin sent for this map: an older editor refuses any other key.
        assert_eq!(
            serde_json::to_string(&map).unwrap(),
            r#"{"name":"M","address":16,"columns":2,"rows":1,"storage":"u8","signed":false,"factor":1.0,"offset":0.0,"unit":"","symbol":"","description":"","folder":""}"#
        );
        map.confidence = Some(87);
        assert_eq!(serde_json::to_value(&map).unwrap()["confidence"], 87);
    }

    #[test]
    fn storage_names_match_the_host() {
        assert_eq!(serde_json::to_string(&Storage::U16HiLo).unwrap(), "\"u16HiLo\"");
        assert_eq!(serde_json::to_string(&Storage::U8).unwrap(), "\"u8\"");
    }
}
