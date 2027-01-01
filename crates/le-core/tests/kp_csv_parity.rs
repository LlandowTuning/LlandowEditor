//! Cross-check the service worker and the desktop importer against paired private WinOLS exports.
use std::{
    collections::BTreeMap,
    env, fs,
    path::Path,
    process::{Command, Stdio},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use le_core::maps::Pack;
use serde_json::{Value, json};

fn same_field(kp: &Value, csv: &Value) -> bool {
    match (kp, csv) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| k == "mapId" || b.get(k).is_some_and(|other| same_field(v, other)))
        }
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_field(a, b)),
        // The native WinOLS CSV exporter rounds floating-point values.
        (Value::Number(a), Value::Number(b)) if a.is_f64() || b.is_f64() => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            (a - b).abs() <= 1e-6_f64.max(b.abs() * 1e-6)
        }
        _ => kp == csv,
    }
}

#[test]
#[ignore = "requires the published definitions worker and the private Ford and Lancia KP and CSV-derived LTDef fixtures"]
fn qualified_kp_maps_match_gateway_csv_results() {
    let worker = env::var_os("LTEDITOR_CHECK_KP_WORKER").expect("set LTEDITOR_CHECK_KP_WORKER");
    let fixtures = env::var_os("LTEDITOR_CHECK_KP_FIXTURES").expect("set LTEDITOR_CHECK_KP_FIXTURES");
    for (dataset, count) in [("ford", 80), ("no2", 6922)] {
        let dir = Path::new(&fixtures).join(dataset);
        let read = |extension: &str| {
            let files: Vec<_> =
                fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == extension)).collect();
            assert_eq!(files.len(), 1);
            fs::read(&files[0]).unwrap()
        };
        let request = json!({
            "FileName": "input.kp", "DefinitionBytes": STANDARD.encode(read("kp")),
            "Options": {"InputFormat":"kp", "DesktopPackElementId":"flash", "DesktopPackImageLength":16 << 20}
        });
        let mut child = Command::new(&worker).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        serde_json::to_writer(child.stdin.take().unwrap(), &request).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(response["Report"]["Status"], "Completed");
        let raw = STANDARD.decode(response["JsonBytes"].as_str().unwrap()).unwrap();
        let receipt: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(receipt["format"], "winols-kp-839");
        let kp: Pack = serde_json::from_value(receipt["pack"].clone()).unwrap();
        kp.validate().unwrap();
        assert_eq!(kp.maps.len(), count);
        let csv = le_core::ltdef::read(
            &read("ltdef"),
            &[le_core::ltdef::ElementInfo { element_id: "flash".into(), name: "".into(), length: 16 << 20, sha256: String::new() }],
            None,
        )
        .unwrap()
        .imported;
        // These two native CSVs also list statistical candidates that were never saved into the KP.
        // Their saved maps have IdName, including duplicates that must be matched independently.
        let mut saved = BTreeMap::<String, Vec<Value>>::new();
        for map in csv.pack.maps.iter().filter(|m| !m.symbol.is_empty()) {
            saved.entry(map.symbol.clone()).or_default().push(serde_json::to_value(map).unwrap());
        }
        assert_eq!(saved.values().map(Vec::len).sum::<usize>(), count);
        for map in kp.maps {
            let records = saved.get_mut(&map.symbol).expect("saved WinOLS symbol");
            let got = serde_json::to_value(&map).unwrap();
            let index = records.iter().position(|v| same_field(&got, v)).unwrap_or_else(|| {
                let different: Vec<_> = got
                    .as_object()
                    .unwrap()
                    .iter()
                    .filter(|(k, v)| *k != "mapId" && records.iter().all(|csv| !same_field(v, &csv[*k])))
                    .map(|(k, _)| k)
                    .collect();
                panic!("{dataset}: differing fields for {} at {:#x}: {:?}", map.symbol, map.address, different)
            });
            records.swap_remove(index);
        }
    }
}
