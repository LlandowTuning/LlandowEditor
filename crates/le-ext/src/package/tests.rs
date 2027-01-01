//! Damaged `.ltplugin` files and `plugin.toml` text: the readers may refuse,
//! they may not panic or ask for memory out of proportion to the input. The
//! cases are the same on every run: a failure prints the seed and the case.

use super::{Manifest, zip};

const SEED: u64 = 0x1719_1A6E_5EED_0001;

struct Rng(u64);

impl Rng {
    /// xorshift64
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Says which case was running when a reader panicked.
struct Case<'a>(&'a str, usize);

impl Drop for Case<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("package fuzz: seed {SEED:#x}, {}, case {}", self.0, self.1);
        }
    }
}

/// Every part of the manifest format, so that damage can reach each check.
const FULL: &str = r#"
id = "demo"
name = "Demo"
version = "1.0.0"
interface = 1
revision = 6
min_editor = "0.0.1"
wasm = "demo.wasm"
description = "d"
author = "a"
capabilities = ["image.read", "maps.propose", "input.read", "net", "log"]
hosts = ["api.example.com"]

[[commands]]
id = "go"
title = "Go"
kind = "detector"
pack = "Found"
params = [{ id = "n", label = "N", default = "4" }]

[[services]]
id = "sum"
kind = "checksum"
title = "Sum"
contract = 1
storage_bytes = 4
variants = ["x"]
covers = "all"
needs_original = true
corrects = true

[[services]]
id = "hex"
kind = "file-convert"
title = "Hex"
extensions = ["hex"]

[[settings]]
id = "mode"
label = "Mode"
kind = "choice"
choices = ["a", "b"]
default = "a"
help = "h"

[[settings]]
id = "key"
label = "Key"
kind = "secret"
required = true

[account]
title = "Example account"
mode = "form"
fields = [{ id = "user", label = "User" }, { id = "pass", label = "Password", secret = true }]
status = true
delivery = true

[ribbon]
title = "Tools"

[[ribbon.groups]]
title = "Analysis"
commands = [{ command = "go", label = "Find", icon = "find" }]
"#;

const CONNECTION: &str = r#"id = "link"
name = "extension Link"
version = "1"
interface = 1
wasm = "link.wasm"
connection = "link"
"#;

const PIECES: &[&str] = &[
    "0",
    "-1",
    "1",
    "4294967295",
    "4294967296",
    "9223372036854775807",
    "99999999999999999999999999",
    "inf",
    "nan",
    "1979-05-27",
    "\"\"",
    "\"../x\"",
    "\"é\"",
    "\"\\u0000\"",
    "[",
    "]",
    "{",
    "}",
    "[[",
    "]]",
    "=",
    ".",
    ",",
    "\"",
    "'",
    "\"\"\"",
    "#",
    "\n",
    "[[services]]\n",
    "[[commands]]\n",
    "[account]\n",
    "[ribbon]\n",
    "fields = []\n",
    "choices = []\n",
    "a.a.a.a.a.a",
    "xn--",
    "*",
    " ",
    "é",
];

fn mutate_text(rng: &mut Rng, good: &str, other: &str) -> Vec<u8> {
    let mut b = good.as_bytes().to_vec();
    for _ in 0..1 + rng.below(3) {
        let at = rng.below(b.len() + 1);
        let end = (at + rng.below(80)).min(b.len());
        match rng.below(8) {
            0 => drop(b.splice(at..end, PIECES[rng.below(PIECES.len())].bytes())),
            1 => {
                // A whole value after an `=` replaced.
                let values: Vec<usize> = b.iter().enumerate().filter(|(_, c)| **c == b'=').map(|(i, _)| i + 1).collect();
                if !values.is_empty() {
                    let from = values[rng.below(values.len())];
                    let to = from + b[from..].iter().position(|&c| c == b'\n').unwrap_or(b.len() - from);
                    b.splice(from..to, PIECES[rng.below(PIECES.len())].bytes());
                }
            }
            2 => {
                let slice = b[at..end].repeat(1 + rng.below(40));
                b.splice(at..at, slice);
            }
            3 => b[at..end].fill(0),
            4 => b[at..end].fill(0xFF),
            5 if at < b.len() => b[at] ^= 1 << rng.below(8),
            6 => b.truncate(at),
            _ => {
                b.truncate(at);
                b.extend_from_slice(&other.as_bytes()[rng.below(other.len())..]);
            }
        }
    }
    b
}

/// The manifest reader, and what a manifest it accepts is then asked for.
fn read_manifest(bytes: &[u8]) {
    let Ok(text) = std::str::from_utf8(bytes) else { return };
    if let Ok(m) = Manifest::parse(text) {
        let _ = (m.required_revision(), m.requested(), m.uses_revision_4());
        for s in &m.services {
            let _ = (s.kind(), s.contract(), s.needs());
        }
    }
}

#[test]
fn damaged_manifests_never_panic() {
    for good in [FULL, CONNECTION] {
        Manifest::parse(good).unwrap();
        for (case, (end, _)) in good.char_indices().enumerate() {
            let _case = Case("cut manifest", case);
            read_manifest(&good.as_bytes()[..end]);
        }
    }
    let mut rng = Rng(SEED);
    for case in 0..4000 {
        let _case = Case("manifest", case);
        let good = if case % 8 == 0 { CONNECTION } else { FULL };
        read_manifest(&mutate_text(&mut rng, good, FULL));
    }
}

/// Nesting deep enough to use up a test thread's stack, were it followed.
#[test]
fn deeply_nested_manifests_are_refused() {
    let n = 100_000;
    for text in [
        format!("a = {}", "[".repeat(n)),
        format!("a = {}{}", "[".repeat(n), "]".repeat(n)),
        format!("a = {}", "{a=".repeat(n)),
        format!("{}a = 1", "a.".repeat(n)),
        format!("[{}a]", "a.".repeat(n)),
        format!("[[{}a]]", "a.".repeat(n)),
    ] {
        assert!(Manifest::parse(&text).is_err());
    }
}

/// The places of every length, count and offset field of a package made of
/// `text` and a module called `demo.wasm` of `wasm` bytes: offset and width.
fn fields(package: &[u8], text: usize, wasm: usize) -> Vec<(usize, usize)> {
    let name = "demo.wasm".len();
    let second = 30 + "plugin.toml".len() + text;
    let central = second + 30 + name + wasm;
    let next = central + 46 + "plugin.toml".len();
    let end = next + 46 + name;
    assert_eq!(end + 22, package.len());
    let mut out = Vec::new();
    // CRC, stored size, real size, name length, extra length.
    for local in [0, second] {
        out.extend([(local + 14, 4), (local + 18, 4), (local + 22, 4), (local + 26, 2), (local + 28, 2)]);
    }
    // The same in the directory, with the comment length, disk and offset.
    for entry in [central, next] {
        out.extend([(entry + 16, 4), (entry + 20, 4), (entry + 24, 4), (entry + 28, 2), (entry + 30, 2), (entry + 32, 2)]);
        out.extend([(entry + 34, 2), (entry + 42, 4)]);
    }
    // Disk numbers, entry counts, directory size and offset, comment length.
    out.extend([(end + 4, 2), (end + 6, 2), (end + 8, 2), (end + 10, 2), (end + 12, 4), (end + 16, 4), (end + 20, 2)]);
    out
}

fn read_package(bytes: &[u8]) {
    let _ = zip::decode(bytes);
}

#[test]
fn damaged_packages_never_panic() {
    let wasm: Vec<u8> = b"\0asm\x01\0\0\0".iter().copied().chain(0..200).collect();
    let good = zip::encode(FULL.as_bytes(), "demo.wasm", &wasm);
    let other = zip::encode(CONNECTION.as_bytes(), "link.wasm", b"\0asm\x01\0\0\0");
    assert!(zip::decode(&good).is_ok() && zip::decode(&other).is_ok());
    for n in 0..good.len() {
        let _case = Case("cut package", n);
        assert!(zip::decode(&good[..n]).is_err());
    }
    for (case, &(at, width)) in fields(&good, FULL.len(), wasm.len()).iter().enumerate() {
        let _case = Case("package field", case);
        let max = if width == 2 { u16::MAX as u64 } else { u32::MAX as u64 };
        let len = good.len() as u64;
        for value in [0, 1, max, max - 1, len - 1, len, len + 1, FULL.len() as u64 + 1, 16 << 20] {
            let mut bad = good.clone();
            bad[at..at + width].copy_from_slice(&value.to_le_bytes()[..width]);
            read_package(&bad);
        }
    }
    let mut rng = Rng(SEED);
    for case in 0..4000 {
        let _case = Case("package", case);
        let mut bad = good.clone();
        let at = rng.below(bad.len());
        let end = (at + 1 + rng.below(80)).min(bad.len());
        match case % 8 {
            0 => bad[at] ^= 1 << rng.below(8),
            1 => bad[at..end].fill(0),
            2 => bad[at..end].fill(0xFF),
            3 => {
                let slice = bad[at..end].repeat(1 + rng.below(20));
                bad.splice(at..at, slice);
            }
            4 => {
                bad.truncate(at);
                bad.extend_from_slice(&other[rng.below(other.len())..]);
            }
            // A well-formed archive (the CRCs agree) around damaged contents,
            // so that the manifest reader is reached.
            5 | 6 => bad = zip::encode(&mutate_text(&mut rng, FULL, CONNECTION), "demo.wasm", &wasm),
            _ => bad = zip::encode(FULL.as_bytes(), ["", "x", "demo.wasm/..", "../x.wasm"][rng.below(4)], &wasm[..rng.below(wasm.len())]),
        }
        read_package(&bad);
    }
}
