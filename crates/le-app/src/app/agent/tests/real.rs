//! Opt-in desktop integration fixture. Inputs stay outside the source tree.
//! A separate client can use the ordinary stdio bridge. The local test operator
//! controls access, approval and completion, independently of the MCP client.
use super::*;
use crate::project::formats_io::{ExportOptions, export_and_record, read_image};
use le_core::{
    Image,
    formats::FileFormat,
    maps::{self, AxisDir, DetectionEvidence},
    preflight,
    project::VersionProps,
};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

mod oracle;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hit {
    header: u64,
    address: u64,
    end: usize,
    columns: u32,
    rows: u32,
    column_major: bool,
    x_axis: Option<AxisLocation>,
    y_axis: Option<AxisLocation>,
}

#[derive(serde::Deserialize)]
struct AxisLocation {
    address: u64,
}

// A layout confirmation for a disposable numerical test. No guess at the
// function, unit or engineering scale of a structurally located table.
fn detected_pack(hits: &[Hit], image: &Image, element: &str, hash: &str) -> Pack {
    let mode = DataMode::U16HiLo;
    let mut pack = Pack::new("Workshop scan", Origin::Scan);
    pack.owner = Some("fixture:Workshop scan".into());
    let mut seen = HashSet::new();
    let mut chosen = Vec::new();
    let mut last = 0;
    for hit in hits {
        assert!(hit.header < hit.address && hit.address < hit.end as u64 && hit.end <= image.len());
        assert!(hit.header >= last, "overlapping scanner results");
        last = hit.end as u64;
        let name = format!("{} {}×{} @ {:X}", if hit.rows == 1 { "KL" } else { "KF" }, hit.columns, hit.rows, hit.address);
        let mut m = maps::MapDef::new(&name, element, hit.address, hit.columns, hit.rows, mode);
        assert_eq!(m.extent().end, hit.end);
        for (axis, record) in [(&mut m.x_axis, &hit.x_axis), (&mut m.y_axis, &hit.y_axis)] {
            if let Some(a) = record {
                axis.source =
                    maps::AxisSource::Memory { address: a.address, storage: mode, signed: false, factor: 1., offset: 0., formula: None };
            }
        }
        m.potential = true;
        m.column_major = hit.column_major;
        m.folder = if hit.rows == 1 { "Curves" } else { "Tables" }.into();
        m.description = format!("{} at 0x{:X}. Raw counts only. Physical units and purpose unknown.", "Fixture header", hit.header);
        m.evidence = Some(DetectionEvidence {
            detector: "Workshop fixture".into(),
            method: "supplied layout".into(),
            source_sha256: hash.into(),
            note: Some("Data span verified against supplied detector metadata. This is a numerical test only.".into()),
            ..Default::default()
        });
        m.validate(image.len()).unwrap();
        if chosen.len() < 6
            && (9..=24).contains(&m.rows)
            && (9..=24).contains(&m.columns)
            && hit.x_axis.is_some()
            && hit.y_axis.is_some()
            && !seen.contains(&(m.rows, m.columns, m.column_major))
        {
            let data: Vec<_> = image.data()[m.extent()].as_chunks::<2>().0.iter().copied().map(u16::from_be_bytes).collect();
            let axes_ok = [AxisDir::X, AxisDir::Y].iter().all(|&dir| {
                let v = m.axis_values(dir, image);
                v.iter().all(|n| *n < 32768.) && v.windows(2).all(|w| w[1] > w[0])
            });
            if axes_ok && data.iter().all(|n| *n < 32000) && data.iter().collect::<HashSet<_>>().len() >= 16 {
                seen.insert((m.rows, m.columns, m.column_major));
                chosen.push(m.map_id.clone());
            }
        }
        pack.maps.push(m);
    }
    assert!(chosen.len() >= 2 && pack.potential_count() > chosen.len());
    pack.confirmed(&chosen).unwrap()
}

fn flag(dir: &Path, name: &str) {
    fs::write(dir.join(name), b"ok").unwrap();
}
fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("Set {name} for this opt-in test"))
}

#[test]
#[ignore = "Interactive real ECU workshop. Requires local image, scanner metadata, new output directory and independent MCP client."]
fn real_ecu_workshop() {
    let dir = PathBuf::from(variable("LE_BENCH_CONTROL"));
    let out = PathBuf::from(variable("LE_BENCH_OUTPUT"));
    let path = PathBuf::from(variable("LE_BENCH_SOURCE"));
    let sha = variable("LE_BENCH_SHA256");
    for f in ["enable", "approve", "finish", "connect.json"] {
        assert!(!dir.join(f).exists());
    }
    let original = read_image(&path, 0).unwrap().bytes;
    assert_eq!(sha256_hex(&original), sha);
    let hits: Vec<Hit> = serde_json::from_slice(&fs::read(dir.join("hits.json")).unwrap()).unwrap();
    let image = Image::new(original.clone());
    fs::create_dir(&out).unwrap();
    let project_path = out.join("Workshop.ltproj");
    let mut project = Project::create(&project_path, "MCP real file workshop", original.clone()).unwrap();
    for (key, name) in [(keys::ECU_MAKER, "LE_BENCH_MAKER"), (keys::ECU_MODEL, "LE_BENCH_MODEL"), (keys::ECU_SOFTWARE, "LE_BENCH_SOFTWARE")]
    {
        project.set_property(key, &variable(name)).unwrap();
    }
    let pack = detected_pack(&hits, &image, &project.manifest().elements[0].element_id, &sha);
    let count = pack.maps.len();
    let confirmed = count - pack.potential_count();
    project.save_pack(pack).unwrap();
    eprintln!("Cross-checked {count} / {} structural entries. {confirmed} layouts confirmed.", hits.len());
    let mut editor = crate::tests::app(&egui::Context::default());
    editor.project = Some(project);
    editor.reload_image();
    assert_eq!(editor.grid.image.data(), original);
    editor.run(&editor.ctx.clone(), crate::chrome::Cmd::Agent);
    let mut h = crate::test_harness()
        .with_size([1440., 1000.])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, editor: &mut EditorWindow| editor.frame(ui, None), editor);
    h.run();
    h.get_by_label("Start read-only").click();
    h.run();
    let link = |h: &Harness<'_, EditorWindow>| h.state().tools.agent.link.is_some();
    assert!(link(&h));
    let config = h.state().tools.agent.link.as_ref().unwrap().config();
    fs::write(dir.join("connect.json"), config).unwrap();
    eprintln!("Listening read-only");
    let start = Instant::now();
    let mut enabled = false;
    let mut approved = None;
    let mut observed = String::new();
    loop {
        assert!(start.elapsed() < Duration::from_secs(1200), "workshop timeout");
        h.step();
        assert!(link(&h));
        if !enabled && dir.join("enable").exists() {
            h.get_by_label("Allow reviewed edits").click();
            h.run();
            assert!(h.state().tools.agent.link.as_ref().unwrap().allow_edits);
            enabled = true;
            flag(&dir, "editable");
        }
        let session = &h.state().tools.agent.link.as_ref().unwrap().session;
        if let Some(review) = session.review() {
            let token = review["token"].as_str().unwrap();
            if token != observed {
                observed = token.to_owned();
                let mut copy = review.clone();
                copy.as_object_mut().unwrap().remove("token");
                copy["changes"] = json!(session.changes());
                fs::write(dir.join("review.json"), serde_json::to_vec_pretty(&copy).unwrap()).unwrap();
                eprintln!("Review {} cells, {} bytes, SHA-256 {}", review["changedCells"], review["changedBytes"], review["sha256"]);
            }
            if approved.is_none() && dir.join("approve").exists() {
                let expected_hash = fs::read_to_string(dir.join("approve")).unwrap();
                assert_eq!(expected_hash.trim(), review["sha256"].as_str().unwrap());
                let handle = review["maps"][0]["map"].as_str().unwrap();
                let n: usize = handle.strip_prefix('m').unwrap().parse().unwrap();
                let p = h.state().project.as_ref().unwrap();
                let map = &p.pack_list().next().unwrap().0.maps[n - 1];
                assert!(!map.potential);
                let (expected, details) = oracle::verify(&original, map, review);
                assert_eq!(p.submitted(), 0);
                let mut report: Value = serde_json::from_slice(&fs::read(dir.join("review.json")).unwrap()).unwrap();
                report["independentCalculation"] = details;
                report["detected"] = json!({"scannerEntries16Bit":hits.len(),"validated":count,"confirmedLayouts":confirmed,
                    "address":map.address,"columnMajor":map.column_major,"rows":map.rows,"columns":map.columns,"description":map.description});
                approved = Some((expected, report));
                h.run();
                h.get_by_label("Approve preview").scroll_to_me();
                h.run();
                h.get_by_label("Approve preview").click();
                h.run();
                h.get_by_label("MCP · approved");
                flag(&dir, "approved");
            }
        }
        let p = h.state().project.as_ref().unwrap();
        if p.submitted() == 0 {
            assert_eq!(h.state().grid.image.changed_bytes(), 0);
        } else if !dir.join("applied").exists() {
            assert_eq!(p.submitted(), p.acknowledged());
            let expected = &approved.as_ref().unwrap().0;
            assert_eq!(sha256_hex(h.state().grid.image.data()), sha256_hex(expected));
            assert!(p.working(0) == Some(expected.as_slice()));
            flag(&dir, "applied");
        }
        if dir.join("finish").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(35));
    }
    h.get_by_label("Stop").click();
    h.run();
    assert!(!link(&h));
    fs::remove_file(dir.join("connect.json")).unwrap();
    let (expected, mut report) = approved.unwrap();
    let a = h.state_mut();
    let p = a.project.as_ref().unwrap();
    assert_eq!(p.submitted(), p.acknowledged());
    assert!(p.original(0) == Some(original.as_slice()));
    assert!(a.grid.image.data() == expected);
    let review = preflight::review(p, &expected).unwrap();
    assert_eq!((review.changed_maps, review.unmapped_bytes), (1, 0));
    assert_eq!(report["changedBytes"], review.changed_bytes);
    report["preflight"] = json!({"changedMaps":review.changed_maps,"unmappedBytes":review.unmapped_bytes,
        "findings":review.findings.iter().map(|(k,v)|format!("{k:?} ({})",v.count)).collect::<Vec<_>>()});
    report["journalAcknowledged"] = json!(p.acknowledged());
    a.grid.undo();
    assert!(a.pass_edits_to_project());
    assert!(!a.grid.changes.can_undo());
    assert!(a.grid.image.data() == original);
    a.grid.redo();
    assert!(a.pass_edits_to_project());
    assert!(a.grid.image.data() == expected);
    a.close_project();
    let mut reopened = Project::open(&project_path).unwrap();
    assert!(reopened.working(0) == Some(expected.as_slice()));
    let version = reopened.save_version(VersionProps::named("MCP 3D smoothing test - unchecked")).unwrap();
    assert_eq!(reopened.verify_versions().unwrap(), 2);
    assert!(reopened.rebuild_version(&version, 0).unwrap() == expected);
    assert!(reopened.rebuild_version(reopened.root_version_id(), 0).unwrap() == original);
    let file = out.join("MCP-3D-test-UNCHECKED.bin");
    assert!(!file.exists());
    let actual = reopened.working(0).unwrap().to_vec();
    let opts = ExportOptions { format: FileFormat::Binary, base: 0, include_gaps: false };
    let status = export_and_record(Some(&mut reopened), &file, &actual, opts, "MCP test", &[]);
    assert!(status.starts_with("exported "), "{}", status);
    drop(reopened);
    let reopened = Project::open(&project_path).unwrap();
    let receipts = reopened.receipts().unwrap();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].file_sha256, sha256_hex(&expected));
    assert_eq!(receipts[0].version_sha256, receipts[0].file_sha256);
    assert!(reopened.working(0) == Some(expected.as_slice()));
    assert!(read_image(&file, original.len()).unwrap().bytes == expected);
    assert!(read_image(&path, original.len()).unwrap().bytes == original);
    report.as_object_mut().unwrap().remove("approved");
    report.as_object_mut().unwrap().remove("applied");
    report["sourceSha256"] = json!(sha);
    report["length"] = json!(original.len());
    report["verified"] = json!({"sourceUnchanged":true,"imageMatchesIndependentCalculation":true,
       "undo":true,"redo":true,"reopen":true,"savedVersion":version,"verifiedVersions":2,"exportSha256":receipts[0].file_sha256,
       "exportReadback":true,"checksums":receipts[0].checksums});
    fs::write(out.join("verification.json"), serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    eprintln!("Verified source, full working image, undo, redo, journal, versions and export");
}
