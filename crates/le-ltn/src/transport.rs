use std::{
    collections::BTreeMap,
    io::{self, Error, ErrorKind},
    net::{Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket},
    time::{Duration, Instant},
};

use futures_util::{
    SinkExt, StreamExt,
    stream::{SplitSink, SplitStream},
};
use ltn_protocol::wire;
use serde_json::{Value, json};
use tokio::{
    net::{
        TcpStream, lookup_host,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
    time::timeout,
};
use tokio_tungstenite::{
    WebSocketStream, client_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};
use uuid::Uuid;

use crate::Found;

const WS_PATH: &str = "/ltnexus/live";
const WS_PORT: u16 = 50422;

fn authority(input: &str, default: u16) -> Result<String, String> {
    let (host, port) = match input.split_once(':') {
        None => (input, default),
        Some((host, port)) => (host, port.parse::<u16>().ok().filter(|p| *p != 0).ok_or("Invalid LTN port")?),
    };
    if host.is_empty() || host.len() > 253 || !host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) {
        return Err("Enter an LTN host or IPv4 address and optional port".into());
    }
    Ok(format!("{host}:{port}"))
}

/// Blocking, one-shot IPv4 discovery. Run off the UI thread. Only the address
/// on the actual datagram and ports from a matching validated reply are used.
pub fn discover(target: String) -> Result<Vec<Found>, String> {
    let target = authority(target.trim(), wire::DISCOVERY_PORT)?;
    let addr = target.to_socket_addrs().map_err(|e| e.to_string())?.find(SocketAddr::is_ipv4).ok_or("No matching IPv4 address")?;
    probe(addr).map_err(|e| e.to_string())
}

fn probe(addr: SocketAddr) -> io::Result<Vec<Found>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_broadcast(true)?;
    let request = Uuid::new_v4().to_string();
    socket.send_to(&wire::encode(&json!({"type":"discover", "requestId":request}), true)?, addr)?;
    let mut found = BTreeMap::new();
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut packet = [0; wire::MAX_DATAGRAM + 1];
    while found.len() < 128 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        socket.set_read_timeout(Some(remaining))?;
        let (len, sender) = match socket.recv_from(&mut packet) {
            Ok(received) => received,
            Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
            Err(err) => return Err(err),
        };
        let Ok(reply) = wire::decode(&packet[..len], true) else {
            continue;
        };
        if reply["type"] != "source" || reply["requestId"] != request {
            continue;
        }
        let ip = sender.ip();
        let source_id = reply["sourceId"].as_str().unwrap().to_ascii_lowercase();
        found.entry(source_id.clone()).or_insert_with(|| Found {
            name: reply["name"].as_str().unwrap().to_owned(),
            source_id,
            tcp: reply["tcpPort"].as_u64().map(|port| format!("{ip}:{port}")),
            ws: reply["webSocketPort"].as_u64().map(|port| format!("ws://{ip}:{port}{WS_PATH}")),
        });
    }
    Ok(found.into_values().collect())
}

pub(crate) struct Endpoint {
    host_port: String,
    websocket: bool,
}

impl Endpoint {
    pub(crate) fn parse(endpoint: &str) -> Result<Self, String> {
        let endpoint = endpoint.trim();
        let (input, websocket) = if let Some(ws) = endpoint.strip_prefix("ws://") {
            (ws.strip_suffix(WS_PATH).or_else(|| ws.strip_suffix('/')).unwrap_or(ws), true)
        } else {
            (endpoint.strip_prefix("tcp://").unwrap_or(endpoint), false)
        };
        Ok(Self { host_port: authority(input, if websocket { WS_PORT } else { wire::TCP_PORT })?, websocket })
    }

    pub(crate) async fn open(&self) -> io::Result<(Reader, Writer)> {
        timeout(Duration::from_secs(5), async {
            let addresses: Vec<_> = lookup_host(&self.host_port).await?.filter(SocketAddr::is_ipv4).collect();
            let socket = TcpStream::connect(&addresses[..]).await?;
            socket.set_nodelay(true)?;
            if self.websocket {
                let config = WebSocketConfig::default().max_message_size(Some(wire::MAX_BYTES)).max_frame_size(Some(wire::MAX_BYTES));
                let url = format!("ws://{}{WS_PATH}", self.host_port);
                let (ws, _) = client_async_with_config(url, socket, Some(config)).await.map_err(Error::other)?;
                let (writer, reader) = ws.split();
                Ok((Reader::Ws(reader), Writer::Ws(writer)))
            } else {
                let (reader, writer) = socket.into_split();
                Ok((Reader::Tcp(reader), Writer::Tcp(writer)))
            }
        })
        .await?
    }
}

type Ws = WebSocketStream<TcpStream>;
pub(crate) enum Reader {
    Tcp(OwnedReadHalf),
    Ws(SplitStream<Ws>),
}
pub(crate) enum Writer {
    Tcp(OwnedWriteHalf),
    Ws(SplitSink<Ws, Message>),
}

impl Reader {
    pub(crate) async fn read(&mut self) -> io::Result<Value> {
        match self {
            Self::Tcp(reader) => wire::read(reader).await,
            Self::Ws(reader) => {
                timeout(wire::SILENCE, async {
                    loop {
                        match reader.next().await.transpose().map_err(Error::other)? {
                            Some(Message::Text(text)) => {
                                return wire::decode(text.as_bytes(), false);
                            }
                            Some(Message::Ping(_) | Message::Pong(_)) => continue,
                            Some(Message::Close(_)) | None => {
                                return Err(Error::new(ErrorKind::UnexpectedEof, "LTN connection closed"));
                            }
                            _ => {
                                return Err(Error::new(ErrorKind::InvalidData, "Expected LTN text message"));
                            }
                        }
                    }
                })
                .await?
            }
        }
    }
}

impl Writer {
    pub(crate) async fn send(&mut self, message: Value) -> io::Result<()> {
        let bytes = wire::encode(&message, false)?;
        match self {
            Self::Tcp(writer) => wire::write(writer, &bytes).await,
            Self::Ws(writer) => {
                let text = String::from_utf8(bytes).map_err(Error::other)?;
                timeout(wire::SILENCE, writer.send(Message::text(text))).await?.map_err(Error::other)
            }
        }
    }
}
