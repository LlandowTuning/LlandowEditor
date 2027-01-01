//! Local MCP for the active desktop editor.
mod http;
mod protocol;
pub use http::{Call, Server, bridge};

#[cfg(test)]
mod tests;
