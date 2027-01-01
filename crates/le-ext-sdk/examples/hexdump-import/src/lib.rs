//! Example file-convert service for a made-up text format: lines of hex bytes,
//! `#` starts a comment, the extension is `hexdump`.
//!
//! ```text
//! # a small image
//! DE AD BE EF 00
//! 01 02 03
//! ```
//!
//! `recognises` looks at the first 4 KiB the editor shows it and answers
//! `true` or `false`; `convert` reads the whole file through `input_read`
//! (capability `input.read`), appends the bytes with `write_output` and answers
//! with one element that points at them.

use le_ext_sdk::serde_json::json;
use le_ext_sdk::{Context, plugin};

/// The bytes of a line (comment removed), or what is wrong with it.
fn line_bytes(line: &str) -> Result<Vec<u8>, String> {
    let data = line.split('#').next().unwrap_or("");
    let mut out = Vec::new();
    for word in data.split_whitespace() {
        if word.len() != 2 {
            return Err(format!("\"{word}\" is not a hex byte (two hex digits)"));
        }
        out.push(u8::from_str_radix(word, 16).map_err(|_| format!("\"{word}\" is not a hex byte (two hex digits)"))?);
    }
    Ok(out)
}

/// All the bytes of `text`, or the first bad line.
fn parse(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        out.extend(line_bytes(line).map_err(|e| format!("line {}: {e}", i + 1))?);
    }
    Ok(out)
}

/// Whether the start of a file looks like this format: some bytes, no bad line.
/// A head cut off in the middle of a line leaves that line out.
fn looks_right(head: &[u8], whole: bool) -> bool {
    let Ok(text) = std::str::from_utf8(head).or_else(|e| std::str::from_utf8(&head[..e.valid_up_to()])) else { return false };
    let mut lines: Vec<&str> = text.lines().collect();
    if !whole && !text.ends_with('\n') {
        lines.pop();
    }
    let mut bytes = 0;
    for line in lines {
        match line_bytes(line) {
            Ok(b) => bytes += b.len(),
            Err(_) => return false,
        }
    }
    bytes > 0
}

fn stem(file_name: &str) -> &str {
    let name = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

fn run(ctx: &Context) -> Result<(), String> {
    let call = ctx.service.as_ref().ok_or("this plugin only offers a service")?;
    let file_name = call.arg_str("file_name").unwrap_or("dump.hexdump");
    match call.op.as_str() {
        "recognises" => {
            let head = le_ext_sdk::read_input(0, 4096)?;
            let whole = (le_ext_sdk::input_len() as usize) <= head.len();
            le_ext_sdk::set_result_json(&looks_right(&head, whole))
        }
        "convert" => {
            let text = le_ext_sdk::read_all_input()?;
            let text = String::from_utf8(text).map_err(|_| "the file is not UTF-8 text".to_string())?;
            let bytes = parse(&text)?;
            if bytes.is_empty() {
                return Err("the file holds no bytes".into());
            }
            let offset = le_ext_sdk::write_output(&bytes)?;
            le_ext_sdk::set_result_json(&json!({
                "elements": [{ "name": stem(file_name), "base_address": null, "offset": offset, "len": bytes.len() }],
                "notes": [format!("{} bytes from hex text", bytes.len())],
            }))
        }
        other => Err(format!("no operation \"{other}\"")),
    }
}

plugin!(run);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lines_of_hex_with_comments() {
        assert_eq!(parse("# head\nDE AD be ef # tail\n\n01\n"), Ok(vec![0xDE, 0xAD, 0xBE, 0xEF, 1]));
        assert!(parse("DE ADX").unwrap_err().starts_with("line 1"));
        assert!(parse("00\nABC").unwrap_err().starts_with("line 2"));
    }

    #[test]
    fn recognises_only_text_that_is_this_format() {
        assert!(looks_right(b"# c\nDE AD\n", true));
        assert!(!looks_right(b"MZ\x90\x00", true));
        assert!(!looks_right(b"# only a comment\n", true));
        assert!(looks_right(b"DE AD\n01 0", false), "the cut-off last line is left out");
    }
}
