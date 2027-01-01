//! Opt-in, receive-only LTN telemetry.
//!
//! Each connection has an independent worker. The UI only polls and changes its
//! selection. No URL, host or subscription is persisted by this crate.
#![forbid(unsafe_code)]

mod session;
mod transport;

pub use transport::discover;

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot, watch};
use uuid::Uuid;

#[derive(Clone, Debug)]
pub struct Found {
    pub name: String,
    pub source_id: String,
    pub tcp: Option<String>,
    pub ws: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub unit: String,
    pub group: String,
    pub numeric: bool,
    pub rate_hz: Option<f64>,
    pub priority: Option<u16>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sample {
    pub id: String,
    pub value: Option<f64>,
    pub text: Option<String>,
    pub quality: String,
    pub sampled_utc: Option<String>,
    pub received_utc: String,
    pub sequence: u64,
    pub origin_source: String,
    pub origin_run: String,
    pub origin_channel: String,
    /// Missing sequence numbers since the preceding observation of this origin.
    pub missing: u64,
}

#[derive(Clone, Debug)]
pub enum Event {
    Status(String),
    Disconnected(String),
    /// Invalidates previous readings. Call select again for the new catalogue.
    Catalog {
        source_id: String,
        run_id: String,
        name: String,
        channels: Vec<Channel>,
    },
    Samples(Vec<Sample>),
    /// Number of samples lost to local backpressure, separate from sequence gaps.
    Dropped(u64),
}

// Each batch is limited to one validated LTN envelope (at most 256 readings).
const EVENT_CAPACITY: usize = 32;
type Selection = (u64, Arc<[String]>);

#[derive(Debug)]
pub struct Client {
    events: Mutex<mpsc::Receiver<Event>>,
    selection: watch::Sender<Selection>,
    // Every catalogue reaches the UI in order. Stamp selection commands so
    // that an old window cannot subscribe to a replacement catalogue.
    catalog_number: AtomicU64,
    // Dropping the sender cancels DNS, the active session or the retry timer.
    _lifetime: oneshot::Sender<()>,
}

impl Client {
    /// Start one connection. The first accepted source is pinned across
    /// reconnects, including when the endpoint was entered manually.
    pub fn connect(endpoint: String, expected_source: Option<String>) -> Result<Self, String> {
        let endpoint = transport::Endpoint::parse(&endpoint)?;
        let expected =
            expected_source.map(|s| Uuid::parse_str(&s).ok().filter(|id| !id.is_nil()).ok_or("Invalid LTN source ID")).transpose()?;
        let (tx, rx) = mpsc::channel(EVENT_CAPACITY);
        let (selection, updates) = watch::channel((0, Arc::default()));
        let (lifetime, stop) = oneshot::channel();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|err| err.to_string())?;
        std::thread::Builder::new()
            .name("LTN receiver".into())
            .spawn(move || {
                runtime.block_on(async {
                    tokio::select! {
                        biased;
                        _ = stop => (),
                        _ = session::run(endpoint, expected, tx, updates) => (),
                    }
                });
                runtime.shutdown_background();
            })
            .map_err(|err| err.to_string())?;
        Ok(Self { events: Mutex::new(rx), selection, catalog_number: AtomicU64::new(0), _lifetime: lifetime })
    }

    /// Replace the selection. Empty means no channels. Unknown IDs are ignored.
    pub fn select(&self, ids: Vec<String>) {
        self.selection.send_replace((self.catalog_number.load(Ordering::Relaxed), ids.into()));
    }

    pub fn poll(&self) -> Option<Event> {
        let mut events = self.events.try_lock().ok()?;
        let event = events.try_recv().ok()?;
        if matches!(event, Event::Catalog { .. }) {
            self.catalog_number.fetch_add(1, Ordering::Relaxed);
        }
        Some(event)
    }
}
