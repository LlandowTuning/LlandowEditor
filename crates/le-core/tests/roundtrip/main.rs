//! Round trips in a seeded loop: what goes out must come back.
//!
//! Every loop is deterministic. A failure prints the seed and case number, and
//! running the same test again reaches the same case with the same numbers.

mod definition;
mod modes;
mod records;
mod scaling;
mod versions;

/// xorshift64. No dependency, and the same numbers on every machine.
pub struct Rng(u64);

impl Rng {
    /// The generator of one case, so a case replays without the ones before it.
    fn for_case(seed: u64, case: u32) -> Rng {
        let mut r = Rng((seed ^ (u64::from(case) + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)) | 1);
        for _ in 0..4 {
            r.next_u64();
        }
        r
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    /// A number from 0 to `n - 1`.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    pub fn flag(&mut self) -> bool {
        self.next_u64() >> 63 == 1
    }

    pub fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())].clone()
    }

    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| (self.next_u64() >> 24) as u8).collect()
    }
}

/// Names the case that was running if it panics, whatever panicked.
struct Replay(u64, u32);

impl Drop for Replay {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("failed at seed {:#x}, case {}", self.0, self.1);
        }
    }
}

pub fn cases(seed: u64, count: u32, mut each: impl FnMut(&mut Rng)) {
    for case in 0..count {
        let _replay = Replay(seed, case);
        each(&mut Rng::for_case(seed, case));
    }
}
