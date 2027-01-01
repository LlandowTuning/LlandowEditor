//! Run an example detector plugin (a folder under crates/le-ext-sdk/examples) on
//! a real file through the host, under the normal limits, and print what it
//! found and what it cost:
//!
//!   cargo run --release -p le-ext --example run_detector -- ff-runs FILE [param=value …]
//!
//! For measuring a plugin's time and fuel on real files.
//!
//! After the file, in any order, also:
//!
//!   order=big|little    the byte order a project would know for this ECU
//!   set:ID=VALUE        one of the plugin's settings, as if the user had saved it
//!   known=FILE.ltdef    the private check, below
//!
//! The private check compares the proposals with a definitions file made for
//! the same image and prints counts only:
//!
//!   cargo run --release -p le-ext --example run_detector -- map-finder FILE known=FILE.ltdef order=big
//!
//! - the maps the definitions list for this image, as tables (two or more
//!   rows and columns), curves (one row or one column) and single values;
//! - of those, the ones proposed: the same address, columns, rows and storage;
//! - the listed maps proposed at the right address with another shape or storage;
//! - the proposals that are not in the list. This is an upper limit on the
//!   false ones, because a definitions file rarely lists every map.
//!
//! It prints no name, no address and none of the plugin's log lines, and it
//! writes nothing about the image anywhere, so the counts can be shared when
//! the files cannot. Keep such files outside the repository.

use std::collections::{BTreeMap, HashSet};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use le_core::{DataMode, Image};
use le_ext::{Ecu, Environment, Grants, Host, Limits, NewMap, RunInput, trust};

const USAGE: &str = "usage: run_detector PLUGIN FILE [param=value …] [order=big|little] [set:ID=VALUE …] [known=FILE.ltdef]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let [plugin, file, rest @ ..] = args else { return Err(USAGE.into()) };
    let mut params = BTreeMap::new();
    let mut settings = Vec::new();
    let mut ecu = Ecu::default();
    let mut known = None;
    for arg in rest {
        let (name, value) = arg.split_once('=').ok_or_else(|| format!("\"{arg}\" is not name=value\n{USAGE}"))?;
        match (name, name.strip_prefix("set:")) {
            (_, Some(id)) => settings.push((id, value)),
            ("known", _) => known = Some(value),
            ("order", _) if matches!(value, "big" | "little") => ecu.byte_order = Some(value.to_string()),
            ("order", _) => return Err(format!("order is big or little, not \"{value}\"")),
            _ => {
                params.insert(name.to_string(), value.to_string());
            }
        }
    }

    let root = std::env::temp_dir().join("lt-run-detector").join(plugin);
    let _ = std::fs::remove_dir_all(&root);
    le_ext::examples::install(&root, &[plugin.as_str()])?;
    let found = trust::discover(&root);
    let host = Host::new(Limits::default());
    let loaded = host.load(found.first().ok_or("the plugin was not installed")?)?;
    let mut grants = Grants::default();
    grants.grant(&loaded.manifest, &found[0].hash, &loaded.manifest.requested());
    // Settings as the editor hands them over: every declared one, its default unless set here.
    let environment = Environment::in_memory();
    for (id, value) in settings {
        environment.set_setting(&loaded.manifest, id, value)?;
    }
    let env = environment.env_for(&loaded.manifest, &loaded.manifest.requested())?;

    let bytes = std::fs::read(file).map_err(|e| format!("the file was not read: {e}"))?;
    let len = bytes.len();
    let known = known.map(|path| Known::read(path, len)).transpose()?;
    let input = RunInput {
        command: "find".into(),
        params,
        image: Arc::new(Image::new(bytes)),
        ranges: vec![0..len],
        selection: false,
        cursor: 0,
        maps: Vec::new(),
        selected_map: None,
        ecu,
        env,
    };
    match (host.run(&loaded, &grants, input, Arc::new(AtomicBool::new(false))), known) {
        (Ok(out), None) => println!(
            "{} maps, {:.2} s, {:.2} G fuel; {}",
            out.maps.len(),
            out.elapsed.as_secs_f64(),
            out.fuel_used as f64 / 1e9,
            out.log.join(" | ")
        ),
        (Ok(out), Some(known)) => {
            known.report(&out.maps);
            println!("{:.2} s, {:.2} G fuel", out.elapsed.as_secs_f64(), out.fuel_used as f64 / 1e9);
        }
        (Err(e), _) => println!("failed: {e}"),
    }
    Ok(())
}

/// What makes a listed map and a proposal the same map: where the values
/// start, columns, rows and storage.
type Key = (u64, u32, u32, DataMode);

fn key(map: &NewMap) -> Key {
    (map.address, map.columns, map.rows, map.storage)
}

/// Tables, curves, single values: the counts are printed in this order.
fn kind(key: &Key) -> usize {
    match (key.1.min(key.2), key.1.max(key.2)) {
        (2.., _) => 0,
        (_, 2..) => 1,
        _ => 2,
    }
}

fn by_kind<'a>(keys: impl Iterator<Item = &'a Key>) -> String {
    let mut counts = [0usize; 3];
    for k in keys {
        counts[kind(k)] += 1;
    }
    format!("{} (tables {}, curves {}, single values {})", counts.iter().sum::<usize>(), counts[0], counts[1], counts[2])
}

/// The maps a definitions file lists for an image.
struct Known {
    /// Each map once, however often the file lists it.
    maps: HashSet<Key>,
    /// Listed maps that do not lie inside the image.
    outside: usize,
    /// The definitions say they are for a file of another length.
    other_length: bool,
}

impl Known {
    fn read(path: &str, image_len: usize) -> Result<Known, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("the definitions file was not read: {e}"))?;
        let file = le_core::ltdef::parse(&bytes).map_err(|e| format!("the definitions file was not read: {e}"))?.file;
        let (inside, outside): (Vec<_>, Vec<_>) = file.maps.iter().partition(|m| m.extent().end <= image_len);
        Ok(Known {
            maps: inside.iter().map(|m| (m.address, m.columns, m.rows, m.storage)).collect(),
            outside: outside.len(),
            other_length: file.target.length != image_len as u64,
        })
    }

    /// Counts only: see the top of this file.
    fn report(&self, proposals: &[NewMap]) {
        let proposed: HashSet<Key> = proposals.iter().map(key).collect();
        let places: HashSet<u64> = proposals.iter().map(|m| m.address).collect();
        let (found, missed): (Vec<&Key>, Vec<&Key>) = self.maps.iter().partition(|k| proposed.contains(*k));
        if self.other_length {
            println!("note: the definitions are for a file of another length");
        }
        if self.outside > 0 {
            println!("listed maps outside this image, not counted: {}", self.outside);
        }
        println!("known maps for this image: {}", by_kind(self.maps.iter()));
        println!("of those, found: {}", by_kind(found.into_iter()));
        println!("right address, another shape or storage: {}", missed.iter().filter(|k| places.contains(&k.0)).count());
        println!("proposals: {}, not in the list: {}", proposals.len(), proposals.iter().filter(|m| !self.maps.contains(&key(m))).count());
    }
}
