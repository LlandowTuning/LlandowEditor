//! Example checksum service: the 16-bit additive sum, big-endian.
//!
//! The editor calls `compute` with the checksum block exactly as it keeps it.
//! The plugin reads the covered ranges through `image_read` (capability
//! `image.read`), adds them as big-endian 16-bit words (a last odd byte is the
//! high byte of a final word), skips the checksum's own storage bytes, and
//! answers with the two bytes of the sum through `set_result`. The editor
//! writes them at the block's storage offset itself, so the service needs no
//! `correct` operation.

use le_ext_sdk::{Block, Context, plugin};

/// Bytes read from the host at a time.
const CHUNK: usize = 64 * 1024;

/// The sum of `data` as big-endian 16-bit words, continuing from `state`
/// (the sum so far, and a high byte waiting for its low byte).
fn add(state: &mut (u16, Option<u8>), data: &[u8]) {
    for &b in data {
        match state.1.take() {
            Some(high) => state.0 = state.0.wrapping_add(u16::from_be_bytes([high, b])),
            None => state.1 = Some(b),
        }
    }
}

fn finish(state: (u16, Option<u8>)) -> u16 {
    match state.1 {
        Some(high) => state.0.wrapping_add(u16::from_be_bytes([high, 0])),
        None => state.0,
    }
}

/// The sum over `block`'s ranges, reading the bytes with `read(offset, len)`.
fn sum(block: &Block, read: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, String>) -> Result<u16, String> {
    let stored = if block.storage.with_complement { 4 } else { 2 };
    let skip = block.storage.offset..block.storage.offset + stored;
    let mut state = (0u16, None);
    for r in &block.ranges {
        let mut at = r.start;
        while at < r.end {
            let want = CHUNK.min((r.end - at) as usize);
            let bytes = read(at, want)?;
            if bytes.len() < want {
                return Err("a covered range runs past the end of the file".into());
            }
            let kept: Vec<u8> = bytes.iter().enumerate().filter(|(i, _)| !skip.contains(&(at + *i as u64))).map(|(_, &b)| b).collect();
            add(&mut state, &kept);
            at += want as u64;
        }
    }
    Ok(finish(state))
}

fn run(ctx: &Context) -> Result<(), String> {
    let call = ctx.service.as_ref().ok_or("this plugin only offers a service")?;
    match call.op.as_str() {
        "compute" => {
            let value = sum(&call.block()?, &mut le_ext_sdk::read_image)?;
            le_ext_sdk::set_result(&value.to_be_bytes())
        }
        other => Err(format!("no operation \"{other}\"")),
    }
}

plugin!(run);

#[cfg(test)]
mod tests {
    use super::*;
    use le_ext_sdk::{BlockStorage, Span};

    fn block(ranges: &[(u64, u64)], offset: u64) -> Block {
        Block {
            id: "b".into(),
            name: "B".into(),
            element_id: String::new(),
            algorithm: le_ext_sdk::serde_json::Value::Null,
            ranges: ranges.iter().map(|&(start, end)| Span { start, end }).collect(),
            storage: BlockStorage { offset, order: "big".into(), with_complement: false },
            needs_original: false,
        }
    }

    #[test]
    fn sums_big_endian_words_and_skips_the_storage_bytes() {
        let image = [0x01u8, 0x02, 0x03, 0x04, 0xEE, 0xEE, 0x05];
        let mut read = |o: u64, n: usize| Ok(image[o as usize..(o as usize + n).min(image.len())].to_vec());
        // 0102 + 0304 + 0500 (the odd last byte is a high byte); the two bytes at 4 are the checksum itself.
        assert_eq!(sum(&block(&[(0, 7)], 4), &mut read), Ok(0x0102 + 0x0304 + 0x0500));
        assert!(sum(&block(&[(0, 9)], 4), &mut read).is_err());
    }
}
