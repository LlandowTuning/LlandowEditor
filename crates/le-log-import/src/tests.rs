use super::*;

#[test]
fn mlg_legacy_and_current_validate_and_scale() {
    let d = Fixture::new();
    for version in [1u16, 2] {
        let (head, desc) = if version == 1 { (22, 55) } else { (24, 89) };
        let mut data = vec![0_u8; head + desc];
        data[..6].copy_from_slice(b"MLVLG\0");
        data[6..8].copy_from_slice(&version.to_be_bytes());
        data[head - 8..head - 4].copy_from_slice(&((head + desc) as u32).to_be_bytes());
        data[head - 1] = 1;
        data[head - 3] = 2;
        data[head] = 3;
        data[head + 1..head + 4].copy_from_slice(b"RPM");
        data[head + 46..head + 50].copy_from_slice(&0.5_f32.to_be_bytes());
        data[head + 50..head + 54].copy_from_slice(&2_f32.to_be_bytes());
        data.extend_from_slice(&[0, 254, 255, 255, 8, 1, 9]);
        data.extend_from_slice(&[0, 255, 0, 0, 8, 2, 99]); // invalid checksum
        data.extend_from_slice(&[0, 0, 0, 1, 8, 3, 11]);
        let log = open(&d.file("valid.log", &data));
        assert_eq!(log.dropped, 1);
        assert_eq!(log.channels[0].samples.len(), 2);
        assert_eq!(log.channels[0].samples[1].number(), Some(1026.5));
        assert!((log.duration() - 0.00002).abs() < 1e-9);
        data[head - 1] = 4;
        assert!(load(&d.file("corrupt.mlg", &data), &Options::default()).is_err());
    }
}

#[test]
fn long_csv_distinguishes_publishers() {
    let d = Fixture::new();
    let log=open(&d.file("export.csv","ElapsedSeconds,Source,ChannelId,Name,Unit,Value,Raw,Text,Quality,StartUtcUnix\n0.2,ECU,rpm,Speed,rpm,1030,2060,,Good,1000\n0.3,Dyno,rpm,Speed,rpm,1040,,,Good,1000\n"));
    assert_eq!(log.channels.len(), 2);
    assert_eq!(log.channels[1].source, "Dyno");
    assert_eq!(log.channels[0].samples[0].t, 0.2);
    assert_eq!(log.start_utc, Some(1000.));
}
use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!("le-log-import-{}-{}", std::process::id(), SERIAL.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn file(&self, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, data).unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for entry in fs::read_dir(&self.0).unwrap().flatten() {
            fs::remove_file(entry.path()).unwrap();
        }
        fs::remove_dir(&self.0).unwrap();
    }
}
fn open(path: &Path) -> Log {
    load(path, &Options::default()).unwrap()
}

#[test]
fn romraider_locale_quoted_headers_and_missing() {
    let dir = Fixture::new();
    let path = dir.file("log.csv", "\u{feff}Time (msec);\"Speed; measured (rpm)\";Pressure [bar]\n200;850;1,20\n450;0;\n500;NaN;2,11\n");
    let view = preview(&path, &Options::default()).unwrap();
    assert_eq!(view.time_unit, TimeUnit::Milliseconds);
    assert!(view.decimal_comma);
    assert_eq!(view.headers.len(), 3);
    let log = open(&path);
    assert_eq!(log.channels[0].name, "Speed; measured");
    assert_eq!(log.channels[0].unit, "rpm");
    assert_eq!(log.channels[0].samples[1].number(), Some(0.));
    assert_eq!(log.channels[0].samples[2].number(), None);
    assert_eq!(log.channels[1].samples[0].number(), Some(1.2));
    assert_eq!(log.channels[1].samples[1].number(), None);
    assert_eq!(log.channels[1].samples[1].t, 0.25);
}

#[test]
fn long_profile_sorted_preserves_types() {
    let d = Fixture::new();
    let path = d.file("custom.txt", "preamble\nid custom|tick|measure|scale\nrpm|700|1200|rpm\ngear|0|Drive|\nrpm|500|1000|rpm\n");
    let opts = Options {
        time_column: Some(1),
        header_row: Some(1),
        time_unit: TimeUnit::Milliseconds,
        channel_column: Some(0),
        value_column: Some(2),
        unit_column: Some(3),
        ..Default::default()
    };
    let json = serde_json::to_string(&opts).unwrap();
    let restored: Options = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, opts);
    let view = preview(&path, &restored).unwrap();
    assert_eq!(view.layout, Layout::Long);
    assert_eq!(view.time_column, 1);
    assert_eq!(view.delimiter, b'|');
    let log = load(&path, &restored).unwrap();
    assert_eq!(log.channels.len(), 2);
    assert_eq!(log.channels[0].id, "rpm");
    assert_eq!(log.channels[0].unit, "rpm");
    assert_eq!(log.channels[0].samples[0].number(), Some(1000.));
    assert_eq!(log.channels[0].samples[0].t, 0.5);
    let other = d.file("next.txt", "preamble\nid custom|tick|measure|scale\nload|0|15|%\nload|250|20|%\n");
    let other = load(&other, &restored).unwrap();
    assert_eq!(other.duration(), 0.25);
    assert_eq!(other.channels[0].id, "load");
    assert_eq!(other.channels[0].unit, "%");
    assert_eq!(log.channels[1].samples[0].text.as_deref(), Some("Drive"));
}

#[test]
fn special_export_headers_and_binary_text_encodings() {
    let dir = Fixture::new();
    let hp =
        open(&dir.file(
            "scan.csv",
            "HP Tuners\n[Channel Information]\n0,1,2\nOffset,RPM,Load\ns,rpm,%\n\n[Channel Data]\n1.0,750,25\n1.5,800,26\n",
        ));
    assert_eq!(hp.format, "HP Tuners");
    assert_eq!(hp.channels[0].unit, "rpm");
    assert_eq!(hp.duration(), 0.5);
    let raw = open(&dir.file(
        "nsp.csv",
        "%DataLog%\nChannel : Throttle Position\nID : 25\nType : Percentage\nLog : Test\n01:25:30.000,2400\n01:25:30.500,2900\n",
    ));
    assert_eq!(raw.channels[0].samples[0].raw, Some(2400));
    assert_eq!(raw.channels[0].unit, "raw");
    assert!(!raw.warnings.is_empty());
    let text = "\u{feff}Time (s)\tTemp [°C]\n1\t55\n2\t56".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
    let utf = open(&dir.file("utf16.tsv", text));
    assert_eq!(utf.channels[0].unit, "°C");
}

const NEXUS: &str = "timestamp_utc,channel_id,name,value,unit,quality,detail,raw\n";
#[test]
fn nexus_chain_bidirectional_metadata_and_explicit_restriction() {
    let d = Fixture::new();
    let one = d.file(
        "one.csv",
        format!("{NEXUS}2026-01-01T00:00:01.0000000+00:00,mode,Mode,2,,Good,,128\n2026-01-01T00:00:02Z,mode,Mode,3,,Error,sensor,\n"),
    );
    let meta=d.file("one.meta.json",r#"{"startedUtc":"2026-01-01T00:00:00Z","droppedSamples":3,"channels":[{"id":"mode","name":"Mode","states":[{"value":2,"label":"Auto"}]}],"interruptions":[{"fromUtc":"2026-01-01T00:00:01.3Z","toUtc":"2026-01-01T00:00:01.5Z","detail":"USB"}],"marks":[{"atUtc":"2026-01-01T00:00:01Z","label":"Begin"}]}"#);
    let two = d.file(
        "two.csv",
        format!("{NEXUS}2026-01-01T00:00:05Z,mode,Mode,2,,Good,,128\n2026-01-01T00:00:06Z,user.mark,Mark,1,,Good,,\nbad\n"),
    );
    d.file("two.meta.json", r#"{"continuesFrom":"one.csv"}"#);
    for path in [&one, &two] {
        let log = open(path);
        assert_eq!(log.channels[0].samples.len(), 3);
        assert_eq!(log.channels[0].states[0].1, "Auto");
        assert_eq!(log.channels[0].samples[0].raw, Some(128));
        assert_eq!(log.channels[0].samples[1].number(), None);
        assert_eq!(log.marks.len(), 2);
        assert_eq!(log.marks[0].label, "Begin");
        assert_eq!(log.duration(), 6.);
        assert_eq!(log.gaps.len(), 2);
        assert_eq!(log.gaps[1].end, 5.);
        assert_eq!(log.dropped, 3);
    }
    let log = load_bundle(&one, &[meta], &Options::default()).unwrap();
    assert_eq!(log.duration(), 2.);
    assert_eq!(log.gaps.len(), 1);
    let isolated = load_bundle(&one, &[], &Options::default()).unwrap();
    assert_eq!(isolated.duration(), 1.);
    assert!(isolated.marks.is_empty());
}

#[test]
fn dyno_uses_real_sample_time_and_identity() {
    let d = Fixture::new();
    let csv=d.file("test.csv","# Engine measurement\nRunId,Sequence,TimestampUtc,ElapsedSeconds,Rpm,PowerKw\nA,1,2026-01-01T00:00:05Z,5.0,950,10.1\nA,2,2026-01-01T00:00:06Z,6.0,1250,20\n");
    d.file("test.manifest.csv", "RunId,ChannelKey,Name,Unit,ProviderId\nA,ext:rpm,Engine speed,rpm,tool\n");
    d.file("test.channels.csv","RunId,ChannelKey,Name,Unit,ProviderId,Sequence,ElapsedSeconds,EngineeringValue,RawValue,TextValue,Quality,MissingSequenceCount\nA,ext:rpm,Speed,rpm,tool,10,5.125,1080,42,,Good,2\n");
    let log = open(&csv);
    assert_eq!(log.format, "Dynamometer CSV");
    assert_eq!(log.start_utc, Some(1767225600.));
    assert_eq!(log.channels.len(), 3);
    let c = log.channels.iter().find(|c| c.id == "ext:rpm").unwrap();
    assert_eq!(c.name, "Engine speed");
    assert_eq!(c.source, "tool");
    assert_eq!(c.samples[0].t, 5.125);
    assert_eq!(log.dropped, 2);
    d.file("test.manifest.csv", "RunId,ChannelKey,Name,Unit,ProviderId\nB,ext:rpm,Engine speed,rpm,tool\n");
    assert!(load(&csv, &Options::default()).is_err());
}

#[test]
fn vcds_group_clocks_are_independent() {
    let d = Fixture::new();
    let log = open(&d.file(
        "groups.csv",
        "Session\n,TIME,Group A,TIME,Group B\nMarker,STAMP,RPM,STAMP,Pressure\n,,rpm,,kPa\n,1.0,1100,1.25,100\n1,2.0,1200,2.25,108\n",
    ));
    assert_eq!(log.format, "VCDS");
    assert_eq!(log.channels.len(), 2);
    assert_eq!(log.channels[0].samples[0].t, 0.);
    assert_eq!(log.channels[1].samples[0].t, 0.25);
    assert_eq!(log.marks.len(), 1);
}

#[test]
fn headers_units_markers_and_resets() {
    let d = Fixture::new();
    let log = open(
        &d.file("session.msl", "Firmware version\nTime\tRPM\tThrottle\nsec\trpm\t%\n0\t1000\t5\n1\t1100\t10\nMARK note\n0\t1200\t1\n"),
    );
    assert_eq!(log.channels[1].unit, "%");
    assert_eq!(log.marks.len(), 1);
    assert_eq!(log.gaps.len(), 1);
    assert!(log.duration() > 1.);
    let log = open(&d.file("multi.maxxlog", "Time\tRPM\n23:59:59.5\t1000\n00:00:00.5\t1100\n"));
    assert_eq!(log.duration(), 1.);
    let log = open(&d.file("tool.csv", "Time,Marker,nmot\nElapsed,Mark,Engine speed\ns,,rpm\n0,0,600\n1,1,700\n2,1,750\n"));
    assert_eq!(log.channels[0].name, "Engine speed");
    assert_eq!(log.channels[0].id, "nmot");
    assert_eq!(log.channels[0].unit, "rpm");
    assert_eq!(log.marks.len(), 1);
}

#[test]
fn malformed_and_non_recordings_return_errors() {
    let d = Fixture::new();
    for fixture in ["", "Time,RPM\n", "abc\0def", "Name,Unit\nRPM,rpm\n", "Time,RPM\nbad,1200\n"] {
        assert!(load(&d.file("x.csv", fixture), &Options::default()).is_err());
    }
}
