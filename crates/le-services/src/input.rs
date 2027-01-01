//! What every hosted operation that uploads bytes checks before sending.

/// The most bytes one upload may carry.
pub const MAX_INPUT_BYTES: u64 = 64 << 20;

/// An element ID the service accepts: 1 to 64 characters of letters, digits and `._~-`.
pub fn valid_element_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'~' | b'-'))
}
