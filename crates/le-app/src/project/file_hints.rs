//! Details read from an ECU file's name and folders, as reading tools name
//! them ("vag_continental_simos18.1_obd_virtualmaps_wvwzzzauzfw000001_….bin",
//! "…\AB12CDE\bmw_bosch_edc17c50_….bin"): the VIN, the make its maker code
//! gives, a UK licence plate, and the ECU maker and model. Only whole tokens
//! count, so a part number is not taken for a VIN.

use std::path::Path;

use le_core::index::keys;

/// Tokens of the file's name and its two parent folders, upper case.
fn tokens(path: &Path) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(stem) = path.file_stem() {
        parts.push(stem.to_string_lossy().into_owned());
    }
    for dir in path.ancestors().skip(1).take(2) {
        if let Some(name) = dir.file_name() {
            parts.push(name.to_string_lossy().into_owned());
        }
    }
    parts
        .iter()
        .flat_map(|p| {
            p.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
                .map(|t| t.trim_matches('.').to_ascii_uppercase())
                .collect::<Vec<_>>()
        })
        .filter(|t| !t.is_empty())
        .collect()
}

pub use le_core::project::upkeep::is_vin;

/// The make a VIN's maker code (its first three characters) stands for.
pub fn make_of_vin(vin: &str) -> Option<&'static str> {
    const WMI: [(&str, &str); 34] = [
        ("WVW", "Volkswagen"),
        ("WV1", "Volkswagen"),
        ("WV2", "Volkswagen"),
        ("WV3", "Volkswagen"),
        ("WAU", "Audi"),
        ("WUA", "Audi"),
        ("TRU", "Audi"),
        ("TMB", "Skoda"),
        ("VSS", "Seat"),
        ("VSE", "Seat"),
        ("WBA", "BMW"),
        ("WBS", "BMW"),
        ("WBY", "BMW"),
        ("WMW", "Mini"),
        ("WDD", "Mercedes-Benz"),
        ("WDB", "Mercedes-Benz"),
        ("WDC", "Mercedes-Benz"),
        ("W1K", "Mercedes-Benz"),
        ("W1N", "Mercedes-Benz"),
        ("WP0", "Porsche"),
        ("WP1", "Porsche"),
        ("WF0", "Ford"),
        ("YV1", "Volvo"),
        ("YV4", "Volvo"),
        ("VF1", "Renault"),
        ("VF3", "Peugeot"),
        ("VF7", "Citroën"),
        ("ZFA", "Fiat"),
        ("W0L", "Opel"),
        ("W0V", "Opel"),
        ("SAJ", "Jaguar"),
        ("SAL", "Land Rover"),
        ("SB1", "Toyota"),
        ("KNA", "Kia"),
    ];
    let wmi = vin.get(..3)?;
    WMI.iter().find(|(w, _)| *w == wmi).map(|(_, m)| *m)
}

/// A current-style UK plate: two letters, two digits, three letters.
fn is_uk_plate(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() == 7
        && b[..2].iter().all(u8::is_ascii_uppercase)
        && b[2..4].iter().all(u8::is_ascii_digit)
        && b[4..].iter().all(u8::is_ascii_uppercase)
}

const ECU_MAKERS: [(&str, &str); 15] = [
    ("BOSCH", "Bosch"),
    ("CONTINENTAL", "Continental"),
    ("SIEMENS", "Siemens"),
    ("DELPHI", "Delphi"),
    ("DENSO", "Denso"),
    ("MARELLI", "Marelli"),
    ("MAGNETI", "Marelli"),
    ("VISTEON", "Visteon"),
    ("TEMIC", "Temic"),
    ("VALEO", "Valeo"),
    ("HITACHI", "Hitachi"),
    ("MITSUBISHI", "Mitsubishi"),
    ("KEFICO", "Kefico"),
    ("TRANSTRON", "Transtron"),
    ("SAGEM", "Sagem"),
];

const MAKES: [(&str, &str); 18] = [
    ("BMW", "BMW"),
    ("AUDI", "Audi"),
    ("VW", "Volkswagen"),
    ("VOLKSWAGEN", "Volkswagen"),
    ("SKODA", "Skoda"),
    ("SEAT", "Seat"),
    ("PORSCHE", "Porsche"),
    ("MERCEDES", "Mercedes-Benz"),
    ("VOLVO", "Volvo"),
    ("FORD", "Ford"),
    ("RENAULT", "Renault"),
    ("PEUGEOT", "Peugeot"),
    ("CITROEN", "Citroën"),
    ("FIAT", "Fiat"),
    ("OPEL", "Opel"),
    ("VAUXHALL", "Vauxhall"),
    ("TOYOTA", "Toyota"),
    ("MINI", "Mini"),
];

/// An ECU model token: letters then a digit ("EDC17C50", "SIMOS18.1", "ME7.5").
fn is_ecu_model(t: &str) -> bool {
    let letters = t.bytes().take_while(u8::is_ascii_uppercase).count();
    (2..=6).contains(&letters) && t.len() <= 14 && t.as_bytes().get(letters).is_some_and(u8::is_ascii_digit)
}

/// What the name says, as (property key, value), for `Details::prefill`.
pub fn from_path(path: &Path) -> Vec<(&'static str, String)> {
    let tokens = tokens(path);
    let mut out: Vec<(&'static str, String)> = Vec::new();
    let vin = tokens.iter().find(|t| is_vin(t));
    if let Some(vin) = vin {
        out.push((keys::VIN, vin.clone()));
    }
    let make = vin.and_then(|v| make_of_vin(v)).or_else(|| tokens.iter().find_map(|t| MAKES.iter().find(|(k, _)| k == t).map(|(_, m)| *m)));
    if let Some(make) = make {
        out.push((keys::MAKE, make.to_string()));
    }
    if let Some(plate) = tokens.iter().find(|t| is_uk_plate(t) && vin.is_none_or(|v| !v.contains(t.as_str()))) {
        out.push((keys::LICENCE_PLATE, plate.clone()));
    }
    if let Some(i) = tokens.iter().position(|t| ECU_MAKERS.iter().any(|(k, _)| k == t)) {
        let maker = ECU_MAKERS.iter().find(|(k, _)| *k == tokens[i]).map(|(_, m)| *m).unwrap_or_default();
        out.push((keys::ECU_MAKER, maker.to_string()));
        if let Some(model) = tokens.get(i + 1).filter(|t| is_ecu_model(t)) {
            out.push((keys::ECU_MODEL, ecu_model_text(model)));
        }
    }
    out
}

/// "SIMOS18.1" as "Simos 18.1"; "EDC17C50" and "MED17.5" stay as they are.
fn ecu_model_text(t: &str) -> String {
    if let Some(rest) = t.strip_prefix("SIMOS") {
        return format!("Simos {rest}");
    }
    t.to_string()
}

/// "VIN WVWZZZAUZFW000001 · make Volkswagen", for the dialog.
pub fn describe(found: &[(&'static str, String)]) -> String {
    let label = |k: &str| match k {
        keys::VIN => "VIN",
        keys::MAKE => "make",
        keys::LICENCE_PLATE => "licence plate",
        keys::ECU_MAKER => "ECU maker",
        keys::ECU_MODEL => "ECU model",
        _ => "",
    };
    found.iter().map(|(k, v)| format!("{} {v}", label(k))).collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(found: &'a [(&'static str, String)], key: &str) -> Option<&'a str> {
        found.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str())
    }

    #[test]
    fn a_simos_read_gives_its_vin_make_and_ecu() {
        let p = Path::new(r"reads\vag_continental_simos18.1_obd_virtualmaps_wvwzzzauzfw000001_20261126181047.bin");
        let found = from_path(p);
        assert_eq!(get(&found, keys::VIN), Some("WVWZZZAUZFW000001"));
        assert_eq!(get(&found, keys::MAKE), Some("Volkswagen"));
        assert_eq!(get(&found, keys::ECU_MAKER), Some("Continental"));
        assert_eq!(get(&found, keys::ECU_MODEL), Some("Simos 18.1"));
        assert_eq!(get(&found, keys::LICENCE_PLATE), None);
    }

    #[test]
    fn a_bmw_read_in_a_plate_folder_gives_the_plate() {
        let p =
            Path::new(r"reads\AB12CDE\bmw_bosch_edc17c50_fxx_obd_read_vr00002a50_112_022_009_00000a0a_006_028_000.bin_20261128104942.bin");
        let found = from_path(p);
        assert_eq!(get(&found, keys::VIN), None, "part numbers are not VINs");
        assert_eq!(get(&found, keys::MAKE), Some("BMW"));
        assert_eq!(get(&found, keys::LICENCE_PLATE), Some("AB12CDE"));
        assert_eq!(get(&found, keys::ECU_MAKER), Some("Bosch"));
        assert_eq!(get(&found, keys::ECU_MODEL), Some("EDC17C50"));
    }

    #[test]
    fn only_whole_vin_shaped_tokens_count() {
        assert!(is_vin("WBA1T12000V000002"));
        assert!(!is_vin("20261126181047123"), "all digits");
        assert!(!is_vin("WVWZZZAUZFW00000O"), "O is not in the VIN alphabet");
        assert!(!is_vin("WVWZZZAUZFW0000011"));
        assert!(from_path(Path::new("stage1.bin")).is_empty());
    }
}
