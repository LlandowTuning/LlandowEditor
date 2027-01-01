//! Authenticated loopback only. A bounded, synchronous queue gives the app
//! sole ownership of project state. Closing the app-side receiver revokes access.
use crate::protocol;
use serde_json::Value;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddrV4, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use uuid::Uuid;

const MAX_REQUEST: usize = 256 * 1024;
const LIMIT: Duration = Duration::from_secs(30);
/// How long, in all, to take what a client still sends after its reply. One client is served at a
/// time, so one that keeps sending must not keep the next one waiting.
const DRAIN_LIMIT: Duration = Duration::from_secs(1);

pub struct Call {
    pub tool: String,
    pub arguments: Value,
    reply: mpsc::Sender<Result<Value, String>>,
    expires: Instant,
}
impl Call {
    pub fn respond(self, result: Result<Value, String>) {
        let _ = self.reply.send(result);
    }
}

pub struct Server {
    port: u16,
    token: String,
    closed: Arc<AtomicBool>,
    rx: mpsc::Receiver<Call>,
}

impl Server {
    pub fn start(wake: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let closed = Arc::new(AtomicBool::new(false));
        let stop = closed.clone();
        let auth = format!("Bearer {token}");
        let (tx, rx) = mpsc::sync_channel::<Call>(1);
        thread::Builder::new()
            .name("editor-mcp".into())
            .spawn(move || {
                // Blocks while idle. Dropping the server sets `closed`, then connects once to wake this accept.
                while !stop.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok(_) if stop.load(Ordering::Acquire) => break,
                        Ok((mut stream, _)) => {
                            let _ = serve(&mut stream, port, &auth, |tool, arguments| {
                                if stop.load(Ordering::Acquire) {
                                    return Err("Editor connection closed".into());
                                }
                                let (reply, receive) = mpsc::channel();
                                tx.try_send(Call { tool, arguments, reply, expires: Instant::now() + LIMIT })
                                    .map_err(|_| "Editor unavailable")?;
                                wake();
                                receive
                                    .recv_timeout(LIMIT)
                                    .map_err(|_| "Editor did not respond. Check the current project before retrying.")?
                            });
                            finish(&mut stream);
                        }
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { port, token, closed, rx })
    }
    pub fn token(&self) -> &str {
        &self.token
    }
    pub fn port(&self) -> u16 {
        self.port
    }
    pub fn next_call(&self) -> Option<Call> {
        self.rx.try_recv().ok().filter(|call| Instant::now() < call.expires)
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        // The accept loop blocks while idle: a loopback connection to our own listener wakes it to see the flag.
        let _ = TcpStream::connect_timeout(&SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port).into(), Duration::from_secs(1));
    }
}

/// Close politely: send the end of the response, then take any request bytes still in flight. Closing
/// with unread data makes Windows reset the connection, which can discard a reply the client has not read.
fn finish(stream: &mut TcpStream) {
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
    let (mut sink, mut left) = ([0u8; 4096], MAX_REQUEST);
    let started = Instant::now();
    while left > 0 && started.elapsed() < DRAIN_LIMIT {
        match stream.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(n) => left = left.saturating_sub(n),
        }
    }
}

fn response(stream: &mut TcpStream, status: &str, body: &[u8]) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)
}

fn serve(stream: &mut TcpStream, port: u16, auth: &str, call: impl FnOnce(String, Value) -> Result<Value, String>) -> io::Result<()> {
    let timeout = Duration::from_secs(3);
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let mut buf = [0u8; 8192];
    let mut n = 0;
    let started = Instant::now();
    let (header, length) = loop {
        if n == buf.len() || started.elapsed() > timeout {
            return response(stream, "400 Bad Request", &[]);
        }
        let count = stream.read(&mut buf[n..])?;
        if count == 0 {
            return Ok(());
        }
        n += count;
        let mut headers = [httparse::EMPTY_HEADER; 48];
        let mut req = httparse::Request::new(&mut headers);
        let header = match req.parse(&buf[..n]) {
            Ok(httparse::Status::Complete(len)) => len,
            Ok(httparse::Status::Partial) => continue,
            Err(_) => return response(stream, "400 Bad Request", &[]),
        };
        let values = |key: &str| req.headers.iter().filter(|h| h.name.eq_ignore_ascii_case(key)).map(|h| h.value).collect::<Vec<_>>();
        let hosts = values("host");
        let keys = values("authorization");
        if hosts.as_slice() != [format!("127.0.0.1:{port}").as_bytes()]
            || !values("origin").is_empty()
            || keys.len() != 1
            || !bool::from(keys[0].ct_eq(auth.as_bytes()))
        {
            return response(stream, "403 Forbidden", &[]);
        }
        if req.path != Some("/mcp") {
            return response(stream, "404 Not Found", &[]);
        }
        if req.method != Some("POST") {
            return response(stream, "405 Method Not Allowed", &[]);
        }
        let lengths = values("content-length");
        let types = values("content-type");
        if !values("transfer-encoding").is_empty()
            || lengths.len() != 1
            || types.len() != 1
            || !types[0].split(|&c| c == b';').next().unwrap_or_default().eq_ignore_ascii_case(b"application/json")
        {
            return response(stream, "400 Bad Request", &[]);
        }
        let Some(length) = std::str::from_utf8(lengths[0]).ok().and_then(|s| s.parse::<usize>().ok()).filter(|&n| n <= MAX_REQUEST) else {
            return response(stream, "413 Content Too Large", &[]);
        };
        break (header, length);
    };
    if n - header > length {
        return response(stream, "400 Bad Request", &[]);
    }
    let mut body = vec![0; length];
    let mut offset = n - header;
    body[..offset].copy_from_slice(&buf[header..n]);
    while offset < length {
        if started.elapsed() > timeout {
            return response(stream, "408 Request Timeout", &[]);
        }
        let read = stream.read(&mut body[offset..])?;
        if read == 0 {
            return Ok(());
        }
        offset += read;
    }
    match protocol::dispatch(&body, call) {
        Some(reply) => response(stream, "200 OK", &serde_json::to_vec(&reply)?),
        None => response(stream, "202 Accepted", &[]),
    }
}

/// A stateless stdio proxy. No URL, project path or executable comes from tool arguments.
pub fn bridge() -> io::Result<()> {
    let invalid = |s| io::Error::new(io::ErrorKind::InvalidInput, s);
    let port: u16 = std::env::var("LE_MCP_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|p| *p != 0)
        .ok_or_else(|| invalid("Set LE_MCP_PORT from the open project"))?;
    let token = std::env::var("LE_MCP_TOKEN")
        .ok()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| invalid("Set LE_MCP_TOKEN from the open project"))?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    loop {
        let mut line = Vec::new();
        if (&mut input).take(MAX_REQUEST as u64 + 1).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.len() > MAX_REQUEST {
            return Err(invalid("Request exceeds 256 KiB"));
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let mut stream = TcpStream::connect_timeout(&SocketAddrV4::new(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(3))?;
        stream.set_read_timeout(Some(LIMIT + Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(3)))?;
        write!(
            stream,
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nAuthorization: Bearer {token}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            line.len()
        )?;
        stream.write_all(&line)?;
        let mut reader = BufReader::new(stream.take(20 * 1024 * 1024));
        let mut status = String::new();
        reader.read_line(&mut status)?;
        if status.starts_with("HTTP/1.1 202 ") {
            continue;
        }
        if !status.starts_with("HTTP/1.1 200 ") {
            return Err(invalid("Editor connection refused. Check the active project and current connection settings."));
        }
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header)? == 0 {
                return Err(invalid("Missing HTTP body"));
            }
            if header == "\r\n" {
                break;
            }
        }
        let result: Value = serde_json::from_reader(reader)?;
        serde_json::to_writer(&mut output, &result)?;
        writeln!(output)?;
        output.flush()?;
    }
}

#[cfg(test)]
mod tests;
