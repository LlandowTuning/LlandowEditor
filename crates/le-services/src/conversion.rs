//! What a signed definition conversion returns (SPEC3 D11, ONL-20/21): KP,
//! A2L, XDF and generic CSV through one route. Only the definition bytes are
//! uploaded. A format is sent only when the capability list offers it (ONL-22).

use serde::Deserialize;
use serde_json::Value;

pub use crate::input::MAX_INPUT_BYTES;

#[derive(Deserialize, Debug, Clone)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Loss {
    pub what: String,
    pub count: usize,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Converted {
    pub format: String,
    pub pack: Value,
    pub skipped: Vec<Skipped>,
    pub losses: Vec<Loss>,
    /// Read-only symbols (A2L MEASUREMENTs, SPEC3 ONL-30), kept as sent. The
    /// contract does not define them yet; an absent field is an empty list.
    #[serde(default)]
    pub symbols: Vec<Value>,
}
