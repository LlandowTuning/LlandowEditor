//! Damaged HTTP requests from a local client: the parser may refuse or drop
//! one, it may not panic, hang or ask for memory the request does not justify.
//! The cases are the same on every run: a failure prints the seed and the case.

use super::*;

const SEED: u64 = 0x4774_9E57_5EED_0001;
const PORT: u16 = 4321;
const AUTH: &str = "Bearer fuzz";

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

/// Says which case was running when the parser panicked.
struct Case(usize);

impl Drop for Case {
    fn drop(&mut self) {
        if thread::panicking() {
            eprintln!("http fuzz: seed {SEED:#x}, case {}", self.0);
        }
    }
}

fn request(body: &str) -> Vec<u8> {
    format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\nContent-Type: application/json\r\nAuthorization: {AUTH}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// Hand `bytes` to `serve` over a real socket and return what it answered. The
/// client sends everything and closes its side, so no read can wait.
fn exchange(listener: &TcpListener, bytes: &[u8]) -> Vec<u8> {
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    client.write_all(bytes).unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    thread::scope(|scope| {
        let answer = scope.spawn(move || {
            // A reset after an early refusal is an answer too.
            let mut answer = Vec::new();
            let _ = client.read_to_end(&mut answer);
            answer
        });
        let _ = serve(&mut server, PORT, AUTH, |_, arguments| Ok(arguments));
        drop(server);
        answer.join().unwrap()
    })
}

const BODIES: &[&str] = &[
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
    r#"{"jsonrpc":"2.0","id":"a","method":"tools/call","params":{"name":"view","arguments":{"limit":4,"map":"x"}}}"#,
    r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#,
];

/// Put where a number, a name or a line end is read.
const PIECES: &[&str] = &[
    "0",
    "1",
    "-1",
    "+5",
    "262143",
    "262144",
    "262145",
    "4294967295",
    "18446744073709551614",
    "18446744073709551615",
    "99999999999999999999",
    " ",
    "\r",
    "\n",
    "\r\n",
    "\r\n\r\n",
    ":",
    ";",
    ",",
    "\0",
    "é",
    "Content-Length: 5\r\n",
    "Content-Type: \r\n",
    "Transfer-Encoding: chunked\r\n",
    "Origin: x\r\n",
    "HTTP/1.1",
    "{",
    "}",
    "\"",
    "null",
    "1e999",
];

#[test]
fn damaged_requests_never_panic() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    for body in &BODIES[..3] {
        let answer = exchange(&listener, &request(body));
        assert!(answer.starts_with(b"HTTP/1.1 20"), "{}", String::from_utf8_lossy(&answer));
    }
    let mut rng = Rng(SEED);
    let good = request(BODIES[1]);
    let mut cases = Vec::new();
    // Cut short at every byte.
    cases.extend((0..good.len()).map(|n| good[..n].to_vec()));
    // The declared length set to each edge, with the body as it is.
    let text = String::from_utf8(good.clone()).unwrap();
    let length = format!("Content-Length: {}", BODIES[1].len());
    for piece in &PIECES[..11] {
        cases.push(text.replace(&length, &format!("Content-Length: {piece}")).into_bytes());
    }
    // More headers than are kept, and a header block that fills the buffer.
    cases.push(text.replace("Host:", &format!("{}Host:", "X: y\r\n".repeat(60))).into_bytes());
    for n in [8000, 8191, 8192, 8193, 20_000] {
        cases.push(text.replace("Host:", &format!("X: {}\r\nHost:", "y".repeat(n))).into_bytes());
    }
    // A body as long as is allowed, and one of nothing but opening brackets.
    cases.push(request(&" ".repeat(MAX_REQUEST)));
    cases.push(request(&"[".repeat(100_000)));
    cases.push(request(&"{\"a\":".repeat(40_000)));
    for _ in 0..2000 {
        let body = BODIES[rng.below(BODIES.len())];
        // Damage to the body alone keeps the length right, to reach the JSON.
        let in_body = rng.below(3) == 0;
        let mut bytes = if in_body { body.as_bytes().to_vec() } else { request(body) };
        for _ in 0..1 + rng.below(3) {
            let at = rng.below(bytes.len() + 1);
            let end = (at + rng.below(40)).min(bytes.len());
            match rng.below(7) {
                0 => drop(bytes.splice(at..end, PIECES[rng.below(PIECES.len())].bytes())),
                1 if at < bytes.len() => bytes[at] ^= 1 << rng.below(8),
                2 => bytes[at..end].fill(0),
                3 => bytes[at..end].fill(0xFF),
                4 => {
                    let slice = bytes[at..end].repeat(1 + rng.below(30));
                    bytes.splice(at..at, slice);
                }
                5 => bytes.truncate(at),
                _ => {
                    bytes.truncate(at);
                    let other = request(BODIES[rng.below(BODIES.len())]);
                    bytes.extend_from_slice(&other[rng.below(other.len())..]);
                }
            }
        }
        if in_body {
            bytes = request(&String::from_utf8_lossy(&bytes));
        }
        cases.push(bytes);
    }
    for (i, bytes) in cases.iter().enumerate() {
        let _case = Case(i);
        let started = Instant::now();
        let answer = exchange(&listener, bytes);
        assert!(answer.is_empty() || answer.starts_with(b"HTTP/1.1 "));
        // Less than the read time limit: nothing here should ever wait for it.
        assert!(started.elapsed() < Duration::from_secs(3), "case {i} waited");
    }
}
