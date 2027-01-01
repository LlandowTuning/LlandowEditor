//! The only trusted metadata is the signed UTF-8 string. Neither the server
//! nor an entry can choose a new key, a different origin or an install path.
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use ring::signature;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub(super) const ROOT: &str = "https://llandoweditor.tuning.wales/updates";
const PUBLIC_KEY: &str = include_str!("../../../../packaging/update-public-key.hex");
pub(super) const MAX_FEED: u64 = 256 << 10;
pub(super) const MAX_EDITOR: u64 = 512 << 20;
/// How long the site may send nothing before a download is given up.
const SILENCE: Duration = Duration::from_secs(30);
/// How long a release file may take to start arriving: finding the site, the
/// TLS handshake and the response headers.
const HEADERS: Duration = Duration::from_secs(30);
/// How long a signed list may take, from the request to the last byte. The
/// launch waits for the editor list before anything opens.
const LIST: Duration = Duration::from_secs(10);
/// The slowest download worth waiting for. A connection that sends a byte now
/// and then is never silent long enough to be given up otherwise.
const FLOOR: Floor = Floor { bytes: 256 << 10, window: Duration::from_secs(60) };

#[derive(Clone, Copy)]
pub(super) struct Floor {
    /// A download must bring at least this much in every `window`.
    pub bytes: u64,
    pub window: Duration,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(super) struct Catalogue {
    schema: u32,
    editors: Vec<Editor>,
    #[serde(default)]
    pub plugins: Vec<Plugin>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(super) struct Editor {
    edition: String,
    target: String,
    format: String,
    source_sha256: Option<String>,
    #[serde(default)]
    catalogue_only: bool,
    #[serde(flatten)]
    pub file: File,
}

#[derive(Deserialize, Debug)]
pub(super) struct Plugin {
    pub id: String,
    pub replaces: Vec<String>,
    #[serde(flatten)]
    pub file: File,
}

#[derive(Deserialize, Debug)]
pub(super) struct File {
    pub version: String,
    pub sha256: String,
    pub size: u64,
    pub url: String,
}

pub(super) fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl File {
    pub(super) fn valid(&self, root: &str, format: &str, max: u64) -> bool {
        (1..=max).contains(&self.size)
            && digest(&self.sha256)
            && self.url == format!("{root}/files/{}.{format}", self.sha256)
            && Version::parse(&self.version).is_ok_and(|v| v.pre.is_empty() && v.build.is_empty())
    }

    pub fn download(&self, client: &impl Source, mut out: impl Write, active: impl Fn() -> bool) -> Result<(), String> {
        if !active() {
            return Err("Updates cancelled.".into());
        }
        let stream = client.get(&self.url, None)?.ok_or("The release file was not found.")?.take(self.size + 1);
        let chunks = chunks(stream)?;
        let mut remaining = self.size;
        let mut hash = Sha256::new();
        let floor = client.floor();
        let (mut since, mut arrived) = (Instant::now(), 0);
        while active() {
            if since.elapsed() >= floor.window {
                // All the bytes are here and the end of the body is not.
                if remaining == 0 {
                    return Err("Download interrupted.".into());
                }
                if arrived < floor.bytes {
                    return Err("The download was too slow to finish.".into());
                }
                (since, arrived) = (Instant::now(), 0);
            }
            let chunk = match chunks.recv_timeout(floor.window.saturating_sub(since.elapsed())) {
                Ok(Ok(chunk)) => chunk,
                Err(RecvTimeoutError::Timeout) => continue,
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => return Err("Download interrupted.".into()),
            };
            if chunk.is_empty() {
                if remaining != 0 || hex::encode(hash.finalize()) != self.sha256 {
                    return Err("The download did not match the signed release.".into());
                }
                return Ok(());
            }
            let n = chunk.len() as u64;
            remaining = remaining.checked_sub(n).ok_or("Download larger than advertised.")?;
            arrived += n;
            hash.update(&chunk);
            out.write_all(&chunk).map_err(|e| format!("Could not save the update. {e}"))?;
            if remaining == 0 {
                // One window for the end of the body, however late in this one it is.
                since = Instant::now();
            }
        }
        Err("Updates cancelled.".into())
    }
}

/// Read on a thread of its own, so that a limit holds while a read is still
/// waiting: TLS returns nothing until a whole record has arrived. An empty
/// chunk is the end. The thread stops once nobody is listening.
fn chunks(mut stream: impl Read + Send + 'static) -> Result<Receiver<std::io::Result<Vec<u8>>>, String> {
    let (send, chunks) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("update download".into())
        .spawn(move || {
            loop {
                let mut chunk = vec![0; 65536];
                let read = stream.read(&mut chunk).map(|n| {
                    chunk.truncate(n);
                    chunk
                });
                let last = !matches!(&read, Ok(chunk) if !chunk.is_empty());
                if send.send(read).is_err() || last {
                    break;
                }
            }
        })
        .map_err(|_| "Could not start the download.")?;
    Ok(chunks)
}

pub(super) trait Source {
    /// `total` limits the whole request. Without it only a silent connection
    /// ends it, so a slow link still finishes a large file.
    fn get(&self, url: &str, total: Option<Duration>) -> Result<Option<Box<dyn Read + Send>>, String>;

    fn floor(&self) -> Floor {
        FLOOR
    }

    fn list_limit(&self) -> Duration {
        LIST
    }
}

/// The update site as the editor reaches it.
pub(super) struct Client {
    agent: ureq::Agent,
    headers: Duration,
    floor: Floor,
}

impl Source for Client {
    fn floor(&self) -> Floor {
        self.floor
    }

    fn get(&self, url: &str, total: Option<Duration>) -> Result<Option<Box<dyn Read + Send>>, String> {
        let mut request = self.agent.get(url).set("Accept-Encoding", "identity");
        if let Some(total) = total {
            request = request.timeout(total);
        }
        const UNAVAILABLE: &str = "The update site is unavailable. The editor will try again next time.";
        // ureq has no limit that ends with the headers and leaves the body
        // alone, so the wait is timed from outside. A request given up this way
        // is left to end with its connection.
        let (answer, answered) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("update request".into())
            .spawn(move || {
                let _ = answer.send(request.call());
            })
            .map_err(|_| UNAVAILABLE)?;
        let response = match answered.recv_timeout(total.unwrap_or(self.headers)).map_err(|_| UNAVAILABLE)? {
            Ok(response) => response,
            Err(ureq::Error::Status(404, _)) => return Ok(None),
            Err(_) => return Err(UNAVAILABLE.into()),
        };
        if response.status() != 200 {
            return Err("Unexpected response from the update site.".into());
        }
        Ok(Some(Box::new(response.into_reader())))
    }
}

pub(super) fn https() -> Client {
    client(SILENCE, HEADERS, FLOOR)
}

pub(super) fn client(silence: Duration, headers: Duration, floor: Floor) -> Client {
    // Every address asked for lies under `ROOT`, so one choice of proxy holds for them all.
    let agent = crate::proxy::agent(ureq::AgentBuilder::new(), "llandoweditor.tuning.wales")
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(silence)
        .timeout_write(silence)
        // ureq 2 drops these limits from a connection it keeps for another request.
        .max_idle_connections(0)
        .build();
    Client { agent, headers, floor }
}

pub(super) fn key() -> Result<Vec<u8>, String> {
    hex::decode(PUBLIC_KEY.trim()).map_err(|_| "Missing release key.".into())
}

pub(super) fn fetch_bytes(client: &impl Source, url: &str) -> Result<Option<Vec<u8>>, String> {
    const UNREADABLE: &str = "Could not read the update list.";
    // ureq's own limit starts again with every byte of a TLS record, so the time
    // is kept here, once for the request and the body together.
    let (since, limit) = (Instant::now(), client.list_limit());
    let Some(response) = client.get(url, Some(limit))? else { return Ok(None) };
    let chunks = chunks(response.take(MAX_FEED + 1))?;
    let mut bytes = Vec::new();
    loop {
        // A chunk that is ready is returned even when no time is left, so ask first.
        let left = limit.checked_sub(since.elapsed()).filter(|left| !left.is_zero()).ok_or(UNREADABLE)?;
        let chunk = chunks.recv_timeout(left).map_err(|_| UNREADABLE)?.map_err(|_| UNREADABLE)?;
        if chunk.is_empty() {
            return Ok(Some(bytes));
        }
        bytes.extend(chunk);
    }
}

const INVALID: &str = "Invalid release list. No updates applied.";

pub(super) fn authenticated<T: serde::de::DeserializeOwned>(bytes: &[u8], pin: &[u8]) -> Result<T, String> {
    if bytes.len() as u64 > MAX_FEED {
        return Err(INVALID.into());
    }
    let signed: Envelope = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    let sig = hex::decode(signed.signature).map_err(|_| INVALID)?;
    signature::UnparsedPublicKey::new(&signature::ED25519, pin)
        .verify(signed.payload.as_bytes(), &sig)
        .map_err(|_| "The release signature was not recognised. No updates applied.")?;
    serde_json::from_str(&signed.payload).map_err(|_| INVALID.into())
}

impl Catalogue {
    pub fn fetch(client: &impl Source) -> Result<Self, String> {
        let bytes = fetch_bytes(client, &format!("{ROOT}/latest.json"))?.ok_or("The editor release list was not found.")?;
        Self::verify(&bytes, &key()?)
    }

    pub(super) fn verify(bytes: &[u8], pin: &[u8]) -> Result<Self, String> {
        let feed: Self = authenticated(bytes, pin)?;
        let mut apps = BTreeSet::new();
        let mut ids = BTreeSet::new();
        if feed.schema != 1
            || !feed.editors.iter().all(|a| {
                matches!(a.format.as_str(), "exe" | "msi" | "bin" | "dmg" | "appimage")
                    && (!a.catalogue_only || a.format == "exe")
                    && a.source_sha256.as_deref().is_none_or(digest)
                    && a.file.valid(ROOT, &a.format, MAX_EDITOR)
                    && apps.insert((&a.edition, &a.target, &a.format))
            })
            || !feed.plugins.iter().all(|p| {
                !p.id.is_empty()
                    && ids.insert(&p.id)
                    && p.replaces.iter().all(|hash| digest(hash))
                    && p.file.valid(ROOT, "ltplugin", le_ext::package::MAX_PACKAGE_BYTES)
            })
        {
            return Err(INVALID.into());
        }
        Ok(feed)
    }

    pub fn editor(&self, edition: &str, target: &str, format: &str, installed: &str) -> Option<&File> {
        let current = Version::parse(installed).ok()?;
        let entry = self.editors.iter().find(|a| a.edition == edition && a.target == target && a.format == format)?;
        Version::parse(&entry.file.version).ok()?.cmp_precedence(&current).is_gt().then_some(&entry.file)
    }
}
