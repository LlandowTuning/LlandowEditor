//! Map-name translation through the online service:
//! the limits the editor keeps to when it asks. Only the texts are sent: names
//! and descriptions, never addresses, values or the binary.

/// Texts in one request; more are sent in several.
pub const MAX_TEXTS: usize = 200;
/// Longest text sent, in characters; a longer one is not translated.
pub const MAX_TEXT_CHARS: usize = 1_000;
