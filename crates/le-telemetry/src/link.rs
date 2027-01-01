//! A pair of inherited pipes confines the session to the editor and its own child.
//! No listener, rendezvous file, web service or editor-write operation.
use crate::{MapSnapshot, Overlay};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)] // Small bounded queue, map snapshots are the common case.
pub enum ToAnalyser {
    Appearance {
        theme: String,
        font_size: f32,
    },
    Map(MapSnapshot),
    CloseMap(String),
    Focus(String),
    Visit {
        key: String,
        row: usize,
        col: usize,
    },
    Open(PathBuf),
    /// Verified native recording alongside the exact calibration used during the test.
    OpenProjectLog {
        path: PathBuf,
        sha256: String,
        label: String,
    },
    OpenBundle {
        path: PathBuf,
        sidecars: Vec<PathBuf>,
    },
    Transport(Transport),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Transport {
    Toggle,
    Previous,
    Next,
    Live,
}
/// Read-only data in display order. The editor owns all decisions about
/// selection, correction, validity and storage. No offsets or edits cross the pipe.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Worksheet {
    #[serde(default)]
    pub review: ReviewSource,
    #[serde(default)]
    pub support: Vec<Option<CellSupport>>,
    pub key: String,
    pub revision: String,
    pub source: String,
    /// Paired observation count, time-weighted signed error and standard
    /// deviation in the linked table's difference units. None means no data.
    pub evidence: Vec<Option<(usize, f64, f64)>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReviewSource {
    pub recording: String,
    pub interval: Option<(f64, f64)>,
    pub settings: String,
    pub setup: String,
    pub weighted: bool,
    pub logged_target: bool,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CellSupport {
    pub raw: usize,
    pub seconds: f64,
    pub measured: f64,
    /// Share of the mean lookup contributed by each neighbouring cell.
    pub weights: Vec<(usize, f64)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FromAnalyser {
    Worksheet(Worksheet),
    Overlay(Overlay),
    Status(String),
    Clear,
    Position { seconds: f64, duration: f64, playing: bool, live: bool, following: bool, name: String },
}

const LIMIT: usize = 16 * 1024 * 1024;
pub const LINK_ARG: &str = "--editor-pipe-v1";

#[derive(Debug)]
pub struct Link<T, U> {
    tx: mpsc::SyncSender<T>,
    rx: mpsc::Receiver<U>,
    alive: Arc<AtomicBool>,
}
pub type EditorLink = Link<ToAnalyser, FromAnalyser>;
pub type AnalyserLink = Link<FromAnalyser, ToAnalyser>;

fn read_frame<U: DeserializeOwned>(r: &mut impl Read) -> io::Result<U> {
    let mut prefix = [0u8; 4];
    r.read_exact(&mut prefix)?;
    let n = u32::from_be_bytes(prefix) as usize;
    if !(1..=LIMIT).contains(&n) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; n];
    r.read_exact(&mut body)?;
    serde_json::from_slice(&body).map_err(io::Error::other)
}
fn write_frame<T: Serialize>(w: &mut impl Write, msg: &T) -> io::Result<()> {
    let body = serde_json::to_vec(msg).map_err(io::Error::other)?;
    if body.len() > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    w.write_all(&(body.len() as u32).to_be_bytes())?;
    w.write_all(&body)?;
    w.flush()
}

impl<T: Serialize + Send + 'static, U: DeserializeOwned + Send + 'static> Link<T, U> {
    fn new(mut input: impl Read + Send + 'static, mut output: impl Write + Send + 'static) -> Self {
        let alive = Arc::new(AtomicBool::new(true));
        // Allow a burst when a project replaces up to 32 open maps at once.
        let (tx, outgoing) = mpsc::sync_channel::<T>(72);
        let (incoming, rx) = mpsc::sync_channel::<U>(16);
        let read_ok = alive.clone();
        thread::spawn(move || {
            while let Ok(msg) = read_frame(&mut input) {
                if incoming.send(msg).is_err() {
                    break;
                }
            }
            read_ok.store(false, Ordering::Release);
        });
        let write_ok = alive.clone();
        thread::spawn(move || {
            for msg in outgoing {
                if write_frame(&mut output, &msg).is_err() {
                    break;
                }
            }
            write_ok.store(false, Ordering::Release);
        });
        Self { tx, rx, alive }
    }
    pub fn send(&self, msg: T) -> Result<(), String> {
        if !self.connected() {
            return Err("Session disconnected".into());
        }
        self.tx.try_send(msg).map_err(|e| e.to_string())
    }
    pub fn poll(&self) -> Option<U> {
        self.rx.try_recv().ok()
    }
    pub fn connected(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
}

impl EditorLink {
    pub fn launch(log: Option<&Path>) -> Result<Self, String> {
        let mut exe = std::env::current_exe().map_err(|e| e.to_string())?;
        exe.set_file_name(format!("llandowanalyser{}", std::env::consts::EXE_SUFFIX));
        let mut cmd = Command::new(&exe);
        cmd.arg(LINK_ARG).stdin(Stdio::piped()).stdout(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // No console for debug builds.
        }
        let mut child =
            cmd.spawn().map_err(|e| format!("Could not start {}. Install Llandow Analyser beside the editor. {e}", exe.display()))?;
        let output = child.stdin.take().ok_or("No analyser input")?;
        let input = child.stdout.take().ok_or("No analyser output")?;
        thread::spawn(move || {
            let _ = child.wait();
        });
        let link = Self::new(input, output);
        if let Some(path) = log {
            link.send(ToAnalyser::Open(path.to_owned()))?;
        }
        Ok(link)
    }
}
impl AnalyserLink {
    /// Reject oversize evidence before queuing it. A failed write in the
    /// worker would otherwise disconnect both applications mid-session.
    pub fn send_worksheet(&self, sheet: Worksheet) -> Result<(), String> {
        let msg = FromAnalyser::Worksheet(sheet);
        if serde_json::to_vec(&msg).map_err(|e| e.to_string())?.len() > LIMIT {
            return Err("Worksheet exceeds 16 MiB. Select a shorter interval or a smaller grid.".into());
        }
        self.send(msg)
    }

    pub fn from_stdio() -> Self {
        Self::new(io::stdin(), io::stdout())
    }
}

/// In-process peers using the same OS pipes and framing as the two executables.
#[cfg(feature = "test-util")]
pub fn test_links() -> io::Result<(EditorLink, AnalyserLink)> {
    let (a, b) = io::pipe()?;
    let (c, d) = io::pipe()?;
    Ok((EditorLink::new(a, d), AnalyserLink::new(c, b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_framing() {
        let msg = ToAnalyser::Visit { key: "Test".into(), row: 4, col: 1 };
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &msg).unwrap();
        assert_eq!(read_frame::<ToAnalyser>(&mut bytes.as_slice()).unwrap(), msg);
        assert!(read_frame::<ToAnalyser>(&mut [255u8; 4].as_slice()).is_err());
        assert!(read_frame::<ToAnalyser>(&mut &bytes[..bytes.len() - 1]).is_err());
    }
}
