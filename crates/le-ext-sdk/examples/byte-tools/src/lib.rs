//! A local, read-only plugin with three commands on a custom ribbon tab.

use le_ext_sdk::{Context, plugin};
use std::cmp::Reverse;

const CHUNK: usize = 64 * 1024;

#[derive(Clone, Copy, Default)]
struct Run {
    start: u64,
    value: u8,
    len: u64,
}

fn analyse(command: &str, ranges: &[[u64; 2]], mut read: impl FnMut(u64, usize) -> Result<Vec<u8>, String>) -> Result<String, String> {
    let mut counts = [0u64; 256];
    let mut current = Run::default();
    let mut longest = Run::default();

    for &[start, end] in ranges {
        let mut at = start;
        while at < end {
            let want = (end - at).min(CHUNK as u64) as usize;
            let bytes = read(at, want)?;
            if bytes.len() != want {
                return Err(format!("Incomplete image read at 0x{at:08X}"));
            }
            for byte in bytes {
                counts[byte as usize] += 1;
                // Adjacent chunks belong to one run. A gap between selected
                // rows breaks it, even when the byte values match.
                if current.value != byte || current.start + current.len != at {
                    current = Run { start: at, value: byte, len: 0 };
                }
                current.len += 1;
                if current.len > longest.len {
                    longest = current;
                }
                at += 1;
            }
        }
    }

    let total: u64 = counts.iter().sum();
    if total == 0 {
        return Ok("No bytes to analyse.".into());
    }
    let result = match command {
        "count-zeros" => {
            let percent = 100. * counts[0] as f64 / total as f64;
            format!("0x00 count {} ({percent:.2}%)", counts[0])
        }
        "common-bytes" => {
            let mut ranked: Vec<_> = counts.into_iter().enumerate().filter(|&(_, n)| n > 0).collect();
            ranked.sort_unstable_by_key(|&(byte, n)| (Reverse(n), byte));
            let top: Vec<_> = ranked.iter().take(5).map(|(byte, n)| format!("0x{byte:02X} ({n})")).collect();
            format!("Most common values  {}", top.join(", "))
        }
        "longest-run" => {
            let Run { start, value, len } = longest;
            format!("Longest run  {len} x 0x{value:02X} at offset 0x{start:08X}")
        }
        _ => return Err(format!("Unknown command {command}")),
    };
    let unit = if total == 1 { "byte" } else { "bytes" };
    Ok(format!("{total} {unit}  |  {result}"))
}

fn run(ctx: &Context) -> Result<(), String> {
    let scope = if ctx.selection { "Selection" } else { "Whole file" };
    let result = analyse(&ctx.command, &ctx.ranges, le_ext_sdk::read_image)?;
    le_ext_sdk::log(&format!("{scope}  |  {result}"));
    Ok(())
}

plugin!(run);

#[cfg(test)]
mod tests {
    use super::*;

    fn report(bytes: &[u8], command: &str, ranges: &[[u64; 2]]) -> String {
        analyse(command, ranges, |at, len| {
            assert!(len <= CHUNK);
            let offset = at as usize;
            Ok(bytes[offset..offset + len].to_vec())
        })
        .unwrap()
    }

    #[test]
    fn whole_file_counts_and_frequencies_are_deterministic() {
        let image = [0, 7, 6, 5, 0, 3, 1, 7];
        let all = [[0, image.len() as u64]];
        assert_eq!(report(&image, "count-zeros", &all), "8 bytes  |  0x00 count 2 (25.00%)");
        assert_eq!(
            report(&image, "common-bytes", &all),
            "8 bytes  |  Most common values  0x00 (2), 0x07 (2), 0x01 (1), 0x03 (1), 0x05 (1)"
        );
    }

    #[test]
    fn disjoint_selection_ignores_gaps_and_preserves_file_offsets() {
        let image = [0, 9, 9, 0, 0, 9, 9, 9, 0, 0];
        let selection = [[1, 3], [5, 9]];
        assert_eq!(report(&image, "count-zeros", &selection), "6 bytes  |  0x00 count 1 (16.67%)");
        assert_eq!(report(&image, "common-bytes", &selection), "6 bytes  |  Most common values  0x09 (5), 0x00 (1)");
        assert_eq!(report(&image, "longest-run", &selection), "6 bytes  |  Longest run  3 x 0x09 at offset 0x00000005");
    }

    #[test]
    fn runs_span_chunks_and_adjacent_ranges_and_keep_the_first_tie() {
        let mut image: Vec<u8> = (0..CHUNK + 6).map(|at| (at % 2) as u8).collect();
        image[CHUNK - 2..].fill(0xFF);
        assert!(
            report(&image, "longest-run", &[[0, CHUNK as u64 + 2], [CHUNK as u64 + 2, image.len() as u64]])
                .ends_with("8 x 0xFF at offset 0x0000FFFE")
        );
        assert!(report(&[4, 4, 7, 7], "longest-run", &[[0, 4]]).ends_with("2 x 0x04 at offset 0x00000000"));
    }

    #[test]
    fn empty_ranges_and_incomplete_reads_do_not_give_false_counts() {
        assert_eq!(report(&[], "count-zeros", &[[0, 0]]), "No bytes to analyse.");
        assert!(analyse("count-zeros", &[[0, 4]], |_, _| Ok(vec![])).is_err());
    }
}
