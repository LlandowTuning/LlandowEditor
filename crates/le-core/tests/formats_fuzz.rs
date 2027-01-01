//! SPEC3 SEC-6: malformed HEX and S-record files fail in a bounded way.
//! Thousands of random layouts are written and read back exactly, then
//! mutated and fed to every reader; random bytes go through too. Nothing may
//! panic, and an image never exceeds the size limit.

use le_core::formats::{
    self, Block, FileFormat, FormatInfo, HexAddressing, HexInfo, HexStart, Layout, LineEnding, ReadOptions, SrecCount, SrecHeader,
    SrecInfo, SrecKind,
};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
    fn bool(&mut self) -> bool {
        self.next() & 1 == 1
    }
}

const LIMIT: usize = 1 << 20;

fn opts(fill: u8) -> ReadOptions {
    ReadOptions { fill, max_len: LIMIT }
}

fn random_layout(rng: &mut Rng) -> (Vec<u8>, Layout) {
    let format = if rng.bool() { FileFormat::IntelHex } else { FileFormat::SRecord };
    // Often near a 64 KiB or 16 MiB boundary, sometimes near the top of 4 GiB.
    let base = match rng.below(4) {
        0 => rng.below(0x200) as u32,
        1 => 0x1_0000 * (1 + rng.below(0xFF) as u32) - rng.below(64) as u32,
        2 => 0x0100_0000 - rng.below(0x100) as u32,
        _ => u32::MAX - 0x5_0000 - rng.below(0x1000) as u32,
    };
    let mut blocks = Vec::new();
    let mut at = base as u64;
    for _ in 0..1 + rng.below(4) {
        let len = 1 + rng.below(300);
        blocks.push(Block { start: at as u32, len: len as u32 });
        let far = rng.bool();
        at += len + 1 + rng.below(if far { 0x1_0000 } else { 40 });
    }
    let mut layout = Layout::new(format, base, 0);
    layout.blocks = blocks;
    layout.fill = rng.next() as u8;
    layout.record_size = 1 + rng.below(64) as u8;
    layout.line_ending = if rng.bool() { LineEnding::CrLf } else { LineEnding::Lf };
    layout.info = match format {
        FileFormat::IntelHex => FormatInfo::IntelHex(HexInfo {
            // Linear only: random spans may need it, and None/Segment widen.
            addressing: HexAddressing::Linear,
            start: match rng.below(3) {
                0 => None,
                1 => Some(HexStart::Linear(rng.next() as u32)),
                _ => Some(HexStart::Segment { cs: rng.next() as u16, ip: rng.next() as u16 }),
            },
        }),
        _ => FormatInfo::SRecord(SrecInfo {
            header: rng.bool().then(|| SrecHeader { address: 0, data: (0..rng.below(40)).map(|_| rng.next() as u8).collect() }),
            data_kind: SrecKind::S3,
            count: match rng.below(3) {
                0 => None,
                1 => Some(SrecCount::S5),
                _ => Some(SrecCount::S6),
            },
            start: rng.bool().then(|| rng.next() as u32),
        }),
    };
    let mut bytes = vec![layout.fill; layout.span() as usize];
    for b in &layout.blocks {
        let off = (b.start - base) as usize;
        for x in &mut bytes[off..off + b.len as usize] {
            *x = rng.next() as u8;
        }
    }
    (bytes, layout)
}

fn mutate(rng: &mut Rng, file: &mut Vec<u8>) {
    for _ in 0..1 + rng.below(3) {
        if file.is_empty() {
            file.push(rng.next() as u8);
            continue;
        }
        let i = rng.below(file.len() as u64) as usize;
        match rng.below(7) {
            0 => file[i] ^= 1 << rng.below(8),
            1 => {
                let alphabet = b"0123456789ABCDEFSs:\n\r G";
                file[i] = alphabet[rng.below(alphabet.len() as u64) as usize];
            }
            2 => {
                file.remove(i);
            }
            3 => file.insert(i, rng.next() as u8),
            4 => file.truncate(i),
            5 => {
                // Duplicate a slice somewhere else (repeated or overlapping records).
                let j = (i + rng.below(80) as usize).min(file.len());
                let piece = file[i..j].to_vec();
                let k = rng.below(file.len() as u64) as usize;
                file.splice(k..k, piece);
            }
            _ => {
                // Swap two lines.
                let text = std::mem::take(file);
                let mut lines: Vec<&[u8]> = text.split(|&b| b == b'\n').collect();
                let a = rng.below(lines.len() as u64) as usize;
                let b = rng.below(lines.len() as u64) as usize;
                lines.swap(a, b);
                *file = lines.join(&b'\n');
            }
        }
    }
}

fn feed(input: &[u8]) {
    let o = opts(0xFF);
    let _ = formats::detect(input);
    for img in [formats::read(input, &o), formats::read_ihex(input, &o), formats::read_srec(input, &o)].into_iter().flatten() {
        assert!(img.bytes.len() <= LIMIT);
        assert_eq!(img.bytes.len() as u64, img.layout.span());
        img.layout.check(&img.bytes).expect("a layout read from a file is consistent");
        // Whatever was read can be written again in every format.
        for f in [FileFormat::Binary, FileFormat::IntelHex, FileFormat::SRecord] {
            formats::write_as(f, &img.bytes, &img.layout).expect("writing a read image succeeds");
        }
    }
}

#[test]
fn random_layouts_round_trip_exactly() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for case in 0..1500 {
        let (bytes, layout) = random_layout(&mut rng);
        let file = formats::write(&bytes, &layout).unwrap_or_else(|e| panic!("case {case}: {e}"));
        assert_eq!(formats::detect(&file), layout.format(), "case {case}");
        let back = formats::read(&file, &opts(layout.fill)).unwrap_or_else(|e| panic!("case {case}: {e}"));
        assert_eq!(back.bytes, bytes, "case {case}");
        assert_eq!(back.layout.blocks, layout.blocks, "case {case}");
        assert_eq!(formats::write(&back.bytes, &back.layout).unwrap(), file, "case {case}: rewrite is byte-identical");
    }
}

#[test]
fn mutated_and_random_inputs_never_panic() {
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    for _ in 0..3000 {
        let (bytes, layout) = random_layout(&mut rng);
        let mut file = formats::write(&bytes, &layout).unwrap();
        mutate(&mut rng, &mut file);
        feed(&file);
    }
    for _ in 0..2000 {
        let len = rng.below(200) as usize;
        let alphabet: &[u8] = if rng.bool() { b":0123456789ABCDEF\n" } else { b"S0123456789ABCDEF\r\n" };
        let text: Vec<u8> = (0..len).map(|_| alphabet[rng.below(alphabet.len() as u64) as usize]).collect();
        feed(&text);
        let raw: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        feed(&raw);
    }
}
