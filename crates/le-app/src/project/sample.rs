//! The sample project of the welcome screen: a small made-up image, maps that
//! name it and a second version with a few cells raised, so a new user can try
//! the map window, the views, versions and compare without a file of their
//! own. Nothing in it comes from a real ECU.

use std::path::{Path, PathBuf};

use le_core::DataMode;
use le_core::maps::{Axis, AxisSource, MapDef, Origin, Pack};
use le_core::project::{Project, VersionProps};

pub(crate) const NAME: &str = "Sample project";
const NOTE: &str = "A made-up sample for trying the editor. The values come from no ECU and must not be written to a vehicle.";
pub(crate) const HINT: &str = "Made-up maps and two versions to try the editor with, kept in your projects folder";
/// The project property that says the editor made this project.
const MARK: (&str, &str) = ("sampleProject", "LlandowEditor");

const LEN: usize = 64 * 1024;
const RPM_16: usize = 0x0800;
const LOAD_16: usize = 0x0820;
const RPM_8: usize = 0x0840;
const LOAD_8: usize = 0x0850;
const FUEL: usize = 0x1000;
const TORQUE: usize = 0x1400;
const IDLE: usize = 0x1500;
const IGNITION: usize = 0x1600;

const RPM: [u16; 16] = [800, 1000, 1250, 1500, 2000, 2500, 3000, 3500, 4000, 4500, 5000, 5500, 6000, 6500, 7000, 7500];
const SMALL_RPM: [u16; 8] = [1000, 2000, 3000, 4000, 5000, 6000, 6500, 7000];

fn put(image: &mut [u8], at: usize, value: u16) {
    image[at..at + 2].copy_from_slice(&value.to_be_bytes());
}

fn word(image: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([image[at], image[at + 1]])
}

/// The Original version's bytes: 64 KiB of erased flash with the tables in it.
/// Whole numbers only, so every build makes the same file.
pub(crate) fn image() -> Vec<u8> {
    let mut image = vec![0xFF; LEN];
    for i in 0..16 {
        put(&mut image, RPM_16 + i * 2, RPM[i]);
        put(&mut image, LOAD_16 + i * 2, (i as u16 + 1) * 10);
    }
    for i in 0..8 {
        put(&mut image, RPM_8 + i * 2, SMALL_RPM[i]);
        put(&mut image, LOAD_8 + i * 2, (i as u16 + 1) * 20);
    }
    // Rises with load, with a gentle hump over engine speed that grows with it.
    for r in 0..16i32 {
        for c in 0..16i32 {
            let hump = 120 - (c - 7) * (c - 7) * 2;
            let raw = 150 + (r + 1) * 60 + hump * (r + 4) / 8;
            put(&mut image, FUEL + (r * 16 + c) as usize * 2, raw as u16);
        }
    }
    for c in 0..16i32 {
        put(&mut image, TORQUE + c as usize * 2, (2600 - (c - 7) * (c - 7) * 22) as u16);
    }
    put(&mut image, IDLE, 850);
    for r in 0..8 {
        for c in 0..8 {
            image[IGNITION + r * 8 + c] = (40 + c * 4 - r * 3) as u8;
        }
    }
    image
}

/// The bytes the "Sample changes" version raises: offsets and new bytes.
pub(crate) fn changes() -> Vec<(usize, Vec<u8>)> {
    let image = image();
    let mut changes = Vec::new();
    for r in 8..12 {
        for c in 6..10 {
            let at = FUEL + (r * 16 + c) * 2;
            changes.push((at, ((u32::from(word(&image, at)) * 105 / 100) as u16).to_be_bytes().to_vec()));
        }
    }
    for c in 6..9 {
        let at = TORQUE + c * 2;
        changes.push((at, (word(&image, at) + 100).to_be_bytes().to_vec()));
    }
    for r in 2..4 {
        for c in 4..6 {
            let at = IGNITION + r * 8 + c;
            changes.push((at, vec![image[at] + 4]));
        }
    }
    changes
}

fn axis(name: &str, unit: &str, address: usize) -> Axis {
    Axis {
        name: name.into(),
        unit: unit.into(),
        source: AxisSource::Memory {
            address: address as u64,
            storage: DataMode::U16HiLo,
            signed: false,
            factor: 1.0,
            offset: 0.0,
            formula: None,
        },
        precision: Some(0),
        ..Axis::default()
    }
}

/// The definitions of the sample's maps, for the project's one memory.
pub(crate) fn pack(element_id: &str) -> Pack {
    let map = |name: &str, address: usize, columns, rows, storage| {
        let mut map = MapDef::new(name, element_id, address as u64, columns, rows, storage);
        map.description = NOTE.into();
        map
    };
    let mut fuel = map("Sample fuel map", FUEL, 16, 16, DataMode::U16HiLo);
    (fuel.factor, fuel.unit, fuel.precision) = (0.01, "ms".into(), Some(2));
    fuel.x_axis = axis("Engine speed", "rpm", RPM_16);
    fuel.y_axis = axis("Load", "%", LOAD_16);
    let mut torque = map("Sample torque limit", TORQUE, 16, 1, DataMode::U16HiLo);
    (torque.factor, torque.unit, torque.precision) = (0.1, "Nm".into(), Some(1));
    torque.x_axis = axis("Engine speed", "rpm", RPM_16);
    let mut idle = map("Sample idle speed", IDLE, 1, 1, DataMode::U16HiLo);
    (idle.unit, idle.precision) = ("rpm".into(), Some(0));
    let mut ignition = map("Sample ignition map", IGNITION, 8, 8, DataMode::U8);
    (ignition.factor, ignition.offset, ignition.unit, ignition.precision) = (0.75, -20.0, "deg".into(), Some(2));
    ignition.x_axis = axis("Engine speed", "rpm", RPM_8);
    ignition.y_axis = axis("Load", "%", LOAD_8);

    let mut pack = Pack::new("Sample maps", Origin::User);
    pack.description = NOTE.into();
    pack.maps = vec![fuel, torque, idle, ignition];
    pack
}

/// The folder name for the `n`th attempt, counting from 1.
fn folder(root: &Path, n: u32) -> PathBuf {
    root.join(if n == 1 { format!("{NAME}.ltproj") } else { format!("{NAME} {n}.ltproj") })
}

fn is_sample(path: &Path) -> bool {
    Project::open_read_only(path).is_ok_and(|p| p.manifest().properties.get(MARK.0).map(String::as_str) == Some(MARK.1))
}

/// The sample project in the projects folder `root`: the one made before, or a
/// new one. Another project that has the name is left alone and the sample is
/// given the next number.
pub(crate) fn open_or_create(root: &Path) -> Result<PathBuf, String> {
    const TRIES: u32 = 50;
    if let Some(made) = (1..=TRIES).map(|n| folder(root, n)).find(|p| p.is_dir() && is_sample(p)) {
        return Ok(made);
    }
    let path = (1..=TRIES)
        .map(|n| folder(root, n))
        .find(|p| !p.exists())
        .ok_or_else(|| format!("there are already {TRIES} folders called {NAME} in the projects folder"))?;
    create(&path).map_err(|e| e.to_string())?;
    Ok(path)
}

fn create(path: &Path) -> Result<(), le_core::project::Error> {
    let mut project = Project::create(path, NAME, image())?;
    let element = project.manifest().elements[0].element_id.clone();
    project.save_pack(pack(&element))?;
    for (at, bytes) in changes() {
        project.write(0, at as u64, &bytes)?;
    }
    let props = VersionProps { name: "Sample changes".into(), notes: "A few cells raised, to try Compare.".into(), state: String::new() };
    project.save_version(props)?;
    project.set_property(le_core::index::keys::NOTES, NOTE)?;
    // Last: a sample that could not be finished is not taken for one later.
    project.set_property(MARK.0, MARK.1)
}

#[cfg(test)]
mod tests;
