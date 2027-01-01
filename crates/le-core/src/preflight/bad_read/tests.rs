use super::*;

/// Repeatable bytes with no pattern in them.
fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 32) as u8
        })
        .collect()
}

fn texts(bytes: &[u8]) -> Vec<String> {
    check(bytes).iter().map(ToString::to_string).collect()
}

#[test]
fn a_random_image_shows_nothing() {
    for len in [256, 4096, 64 * 1024, 1 << 20, 768 * 1024, 100_001] {
        assert_eq!(check(&noise(len)), [], "{len}");
    }
}

#[test]
fn empty_and_tiny_files_show_nothing() {
    for bytes in [&[][..], &[0xFF], &[0, 0], &[7; 255]] {
        assert_eq!(check(bytes), []);
    }
    // Too small to judge a data line.
    let mut small = noise(64 * 1024 - 2);
    small.iter_mut().for_each(|b| *b &= 0x7F);
    assert_eq!(check(&small), []);
}

#[test]
fn one_value() {
    assert_eq!(check(&vec![0xFF; 512 * 1024]), [ReadSign::OneValue { value: 0xFF, count: 512 * 1024, len: 512 * 1024 }]);
    assert_eq!(
        texts(&vec![0xFF; 512 * 1024]),
        [
            "The whole file is the byte FF (512 KiB). An erased chip or a failed read looks like this. Check the connection and read it again."
        ]
    );
    // One byte in a thousand may differ, and no more.
    let mut nearly = vec![0; 100_000];
    for i in 0..100 {
        nearly[i * 997] = 1;
    }
    assert_eq!(check(&nearly), [ReadSign::OneValue { value: 0, count: 99_900, len: 100_000 }]);
    assert_eq!(
        texts(&nearly),
        [
            "Nearly the whole file is the byte 00: 99900 of 100000 bytes. A failed or partial read looks like this. Check the connection and read it again."
        ]
    );
    nearly[1] = 1;
    assert!(!check(&nearly).iter().any(|s| matches!(s, ReadSign::OneValue { .. })));
}

#[test]
fn two_identical_halves_are_two_copies_and_nothing_harsher() {
    let file = noise(512 * 1024).repeat(2);
    assert_eq!(check(&file), [ReadSign::Repeated { copies: 2, block: 512 * 1024 }]);
    assert_eq!(
        texts(&file),
        [
            "The second half of this file is identical to the first (2 x 512 KiB). Some ECUs store two copies. If this one does not, the read may be faulty: an address line may not have been connected."
        ]
    );
    // One differing byte and they are not copies.
    let mut differs = file;
    *differs.last_mut().unwrap() ^= 1;
    assert_eq!(check(&differs), []);
}

#[test]
fn a_block_repeated_many_times() {
    let file = noise(128 * 1024).repeat(8);
    assert_eq!(check(&file), [ReadSign::Repeated { copies: 8, block: 128 * 1024 }]);
    assert_eq!(
        texts(&file),
        [
            "This file is the same 128 KiB block repeated 8 times. Some ECUs store several copies. If this one does not, the read may be faulty: an address line may not have been connected."
        ]
    );
    // A short pattern is counted in blocks no smaller than 256 bytes.
    let pattern = [0xDE, 0xAD, 0xBE, 0xEF].repeat(1024);
    assert_eq!(check(&pattern), [ReadSign::Repeated { copies: 16, block: 256 }]);
}

/// The file as read with address line `bit` not connected: that bit reads as 0.
fn stuck(len: usize, bit: u32) -> Vec<u8> {
    let real = noise(len);
    (0..len).map(|a| real[a & !(1 << bit)]).collect()
}

#[test]
fn a_stuck_address_line_below_the_top() {
    // The lowest bit looked at, a middle one, and the one under the top.
    for bit in [8, 12, 18] {
        assert_eq!(check(&stuck(1 << 20, bit)), [ReadSign::AddressBits { bits: vec![bit], in_copies: false }], "{bit}");
    }
    // Below 256 bytes it is not looked for.
    assert_eq!(check(&stuck(1 << 20, 7)), []);
    assert_eq!(
        texts(&stuck(1 << 20, 12)),
        [
            "Address bit 12 makes no difference: the file is made of pairs of identical 4 KiB blocks. The read may be faulty: an address line may be stuck or not connected."
        ]
    );
    // The top bit is the two halves, and is reported once.
    assert_eq!(check(&stuck(1 << 20, 19)), [ReadSign::Repeated { copies: 2, block: 512 * 1024 }]);
}

#[test]
fn two_stuck_lines_and_one_inside_two_copies() {
    let low = stuck(1 << 20, 9);
    let both: Vec<u8> = (0..low.len()).map(|a| low[a & !(1 << 13)]).collect();
    assert_eq!(check(&both), [ReadSign::AddressBits { bits: vec![9, 13], in_copies: false }]);
    assert_eq!(
        texts(&both),
        [
            "Address bits 9 and 13 make no difference: the file is made of pairs of identical blocks (512 bytes and 8 KiB). The read may be faulty: address lines may be stuck or not connected."
        ]
    );
    let copies = stuck(512 * 1024, 10).repeat(2);
    assert_eq!(
        check(&copies),
        [ReadSign::Repeated { copies: 2, block: 512 * 1024 }, ReadSign::AddressBits { bits: vec![10], in_copies: true }]
    );
    assert!(texts(&copies)[1].contains("each copy is made of pairs of identical 1 KiB blocks"));
}

#[test]
fn a_stuck_data_line() {
    let mut low = noise(64 * 1024);
    low.iter_mut().for_each(|b| *b &= 0x7F);
    assert_eq!(check(&low), [ReadSign::DataBits { mask: 0x80, high: false }]);
    assert_eq!(
        texts(&low),
        [
            "Data bit 7 is 0 in every byte of this file. Text files are like this. In an ECU file it can mean a faulty read: a data line may be stuck or not connected."
        ]
    );
    let mut high = noise(64 * 1024);
    high.iter_mut().for_each(|b| *b |= 0x09);
    assert_eq!(check(&high), [ReadSign::DataBits { mask: 0x09, high: true }]);
    assert_eq!(
        texts(&high),
        ["Data bits 0 and 3 are 1 in every byte of this file. It can mean a faulty read: data lines may be stuck or not connected."]
    );
}

/// The slowest shape found: almost one value, so no earlier exit applies and
/// every address bit is compared nearly to the end.
#[test]
#[ignore = "timing; run in release"]
fn time_the_worst_case_at_64_mib() {
    let len = 64 << 20;
    let mut file = vec![0xFF; len];
    file[len - len / 500..].copy_from_slice(&noise(len / 500));
    for (name, bytes) in [("worst", file), ("healthy", noise(len))] {
        let start = std::time::Instant::now();
        let signs = check(&bytes);
        println!("{name}: {:?} {signs:?}", start.elapsed());
    }
}
