use super::*;
use catalogue::{Floor, ROOT};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::fs;
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

struct Download<'a> {
    body: &'a [u8],
    calls: Cell<usize>,
}
impl<'a> Download<'a> {
    fn new(body: &'a [u8]) -> Self {
        Self { body, calls: Cell::new(0) }
    }
}
impl Source for Download<'_> {
    fn get(&self, url: &str, _: Option<Duration>) -> Result<Option<Box<dyn Read + Send>>, String> {
        assert!(url.starts_with(&format!("{ROOT}/files/")));
        self.calls.set(self.calls.get() + 1);
        Ok(Some(Box::new(Cursor::new(self.body.to_vec()))))
    }
}

pub(super) fn sign(v: &Value) -> (Vec<u8>, Vec<u8>) {
    let key = Ed25519KeyPair::from_seed_unchecked(&[71; 32]).unwrap();
    let payload = v.to_string();
    let signature = hex::encode(key.sign(payload.as_bytes()).as_ref());
    (serde_json::to_vec(&json!({ "payload": payload, "signature": signature })).unwrap(), key.public_key().as_ref().to_vec())
}

fn verify(payload: &Value) -> Result<Catalogue, String> {
    let (signed, pin) = sign(payload);
    Catalogue::verify(&signed, &pin)
}

fn record(data: &[u8], format: &str, version: &str) -> Value {
    let sha256 = hex::encode(Sha256::digest(data));
    json!({ "size":data.len(), "version":version, "sha256":sha256, "url":format!("{ROOT}/files/{sha256}.{format}") })
}

fn editor(data: &[u8]) -> Value {
    let mut file = record(data, "exe", "1.10.0");
    file["edition"] = json!("open");
    file["format"] = json!("exe");
    file["target"] = json!("windows-x86_64");
    json!({"schema":1, "editors":[file], "plugins":[]})
}

#[test]
fn only_an_explicit_host_edition_can_update_an_embedded_editor() {
    use le_services::ui::{Extension, ExtensionInfo, HostContext};

    struct HostEdition(Option<&'static str>);
    impl ExtensionFactory for HostEdition {
        fn info(&self) -> ExtensionInfo {
            unreachable!("a provider's display name cannot select an update")
        }
        fn update_edition(&self) -> Option<&'static str> {
            self.0
        }
        fn start(&self, _: &HostContext<'_>) -> Result<Box<dyn Extension>, String> {
            unreachable!("the update check never starts an extension")
        }
    }
    let factory = |id| Box::new(HostEdition(id)) as Box<dyn ExtensionFactory>;
    assert_eq!(edition(&[]), Some("open"));
    assert_eq!(edition(&[factory(Some("partner"))]), Some("partner"));
    assert_eq!(edition(&[factory(None)]), None);
    assert_eq!(edition(&[factory(Some("open"))]), None);
    assert_eq!(edition(&[factory(Some("partner")), factory(None)]), None);
}

#[test]
fn native_extensions_are_not_distributed_in_the_editor_catalogue() {
    let mut feed = editor(b"editor");
    feed.as_object_mut().unwrap().remove("plugins");
    feed["editors"][0]["source_sha256"] = json!("a".repeat(64));
    feed["editors"][0]["catalogue_only"] = json!(true);
    assert!(verify(&feed).is_ok());
    feed["editors"][0]["companion"] = record(b"module", "dll", "0.1.0");
    assert!(verify(&feed).is_err());
}

#[test]
fn cancelled_or_disabled_update_session_does_not_contact_either_site() {
    let session = Session::default();
    session.cancelled.store(true, Ordering::Release);
    let client = Download::new(b"unreachable");
    assert!(session.check(&client, "open", Path::new("."), &egui::Context::default()).is_err());
    assert_eq!(client.calls.get(), 0);
}

#[test]
fn only_newer_stable_releases_for_the_exact_installation_match() {
    let feed = verify(&editor(b"editor")).unwrap();
    let pick = |edition, target, format, installed| feed.editor(edition, target, format, installed).is_some();
    assert!(pick("open", "windows-x86_64", "exe", "1.9.0"));
    for current in ["1.10.0", "1.10.0+local", "1.11.0", "bad"] {
        assert!(!pick("open", "windows-x86_64", "exe", current));
    }
    assert!(!pick("open", "windows-x86_64", "msi", "1.9.0"));
    assert!(!pick("partner", "windows-x86_64", "exe", "1.9.0"));
    assert!(!pick("open", "windows-aarch64", "exe", "1.9.0"));
}

#[test]
fn forged_ambiguous_or_unsafe_metadata_is_refused() {
    let original = editor(b"editor");
    let (signed, pin) = sign(&original);
    let changed = String::from_utf8(signed.clone()).unwrap().replace("1.10.0", "1.10.1");
    assert!(Catalogue::verify(changed.as_bytes(), &pin).is_err());
    assert!(Catalogue::verify(&signed, &[9; 32]).is_err());
    assert!(Catalogue::verify(&vec![b' '; (256 << 10) + 1], &pin).is_err());
    for (field, value) in [
        ("url", json!("https://llandoweditor.tuning.wales.example.org/evil.exe")),
        ("url", json!(format!("{ROOT}/files/../different.exe"))),
        ("version", json!("3.0.0-rc.1")),
        ("version", json!("3.0.0+build")),
        ("size", json!(0)),
        ("size", json!(512 * 1024 * 1024 + 1)),
        ("sha256", json!("00")),
    ] {
        let mut bad = original.clone();
        bad["editors"][0][field] = value;
        assert!(verify(&bad).is_err());
    }
    let mut duplicate = original.clone();
    duplicate["editors"].as_array_mut().unwrap().push(original["editors"][0].clone());
    assert!(verify(&duplicate).is_err());
}

#[test]
fn only_verified_complete_downloads_replace_the_installed_file() {
    let dir = tempfile::tempdir().unwrap();
    let app = Installation { path: dir.path().join("test.exe"), format: "exe" };
    let old = format!("LlandowEditor-release:{}:", crate::BUILD);
    fs::write(&app.path, &old).unwrap();
    let good = concat!("MZ-LlandowEditor-release:1.10.0:LlandowEditor-package:", env!("LE_BUILD_PACKAGE"), ":").as_bytes();
    let feed = verify(&editor(good)).unwrap();
    let file = feed.editor("open", "windows-x86_64", "exe", "1.0.0").unwrap();
    for bad in [vec![1; good.len()], good[1..].to_vec(), [good, b"!"].concat()] {
        assert!(app.download(file, &Download::new(&bad), || true).is_err());
        assert_eq!(fs::read_to_string(&app.path).unwrap(), old);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    let client = Download::new(good);
    assert!(app.download(file, &client, || false).is_err());
    assert_eq!(client.calls.get(), 0);
    let stage = app.download(file, &client, || true).unwrap();
    fs::write(&stage, b"corrupt").unwrap();
    assert!(app.apply(stage, file).is_err());
    assert_eq!(fs::read_to_string(&app.path).unwrap(), old);
    let stage = app.download(file, &client, || true).unwrap();
    fs::write(&app.path, b"changed").unwrap();
    assert!(app.apply(stage, file).is_err());
    assert_eq!(fs::read(&app.path).unwrap(), b"changed");
    fs::write(&app.path, old).unwrap();
    app.apply(app.download(file, &client, || true).unwrap(), file).unwrap();
    assert_eq!(fs::read(&app.path).unwrap(), good);
}

#[test]
fn only_portable_launches_request_the_release_catalogue_before_opening() {
    #[derive(Default)]
    struct Offline(Cell<usize>);
    impl Source for Offline {
        fn get(&self, url: &str, _: Option<Duration>) -> Result<Option<Box<dyn Read + Send>>, String> {
            assert_eq!(url, format!("{ROOT}/latest.json"));
            self.0.set(self.0.get() + 1);
            Err("offline".into())
        }
    }
    for (format, requests) in [("msi", 0), ("dmg", 0), ("exe", 1), ("bin", 1), ("appimage", 1)] {
        let app = Installation { path: "editor".into(), format };
        let client = Offline::default();
        assert_eq!(bring_up_to_date(&client, Catalogue::fetch, "open", "test", &app, "1.0.0", None), Launch::Continue);
        assert_eq!(client.0.get(), requests, "{format}");
    }
}

#[test]
fn the_background_check_still_requests_newer_installers() {
    let mut newer = semver::Version::parse(crate::BUILD).unwrap();
    newer.patch += 1;
    let target = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    for format in ["msi", "dmg"] {
        let app = Installation { path: "editor".into(), format };
        let mut file = record(b"installer", format, &newer.to_string());
        file["edition"] = json!("open");
        file["format"] = json!(format);
        file["target"] = json!(target);
        let feed = verify(&json!({"schema":1, "editors":[file]})).unwrap();
        // An empty response exercises the request without staging an installer for launch.
        let client = Download::new(b"");
        let session = Session::default();
        assert!(session.editor(&client, &feed, "open", &app, &egui::Context::default()).is_err());
        assert_eq!(client.calls.get(), 1, "{format}");
        assert!(session.installing.lock().unwrap().is_none());
    }
}

#[test]
fn a_launch_installs_a_newer_editor_or_stops_and_opens_when_there_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let app = Installation { path: dir.path().join("test.exe"), format: "exe" };
    let old = format!("LlandowEditor-release:{}:", crate::BUILD);
    fs::write(&app.path, &old).unwrap();
    let good = concat!("MZ-LlandowEditor-release:1.10.0:LlandowEditor-package:", env!("LE_BUILD_PACKAGE"), ":").as_bytes();
    let feed = || verify(&editor(good));
    let launch = |client: &Download, feed, installed, previous| {
        bring_up_to_date(client, |_| feed, "open", "windows-x86_64", &app, installed, previous)
    };

    // Nothing to compare with, or nothing newer: the editor opens and nothing is fetched.
    let client = Download::new(good);
    assert_eq!(launch(&client, Err("offline".into()), "1.0.0", None), Launch::Continue);
    assert_eq!(launch(&client, feed(), "1.10.0", None), Launch::Continue);
    assert_eq!(client.calls.get(), 0);

    // A newer editor that cannot be installed stops the launch and leaves this one in place.
    let Launch::Quit(why) = launch(&Download::new(b"damaged"), feed(), "1.0.0", None) else { panic!("an older editor opened") };
    assert!(why.contains("1.10.0"), "{why}");
    assert_eq!(fs::read_to_string(&app.path).unwrap(), old);

    // An editor that is still old after the launch before it installed the new one does not loop.
    assert!(matches!(launch(&client, feed(), "1.0.0", Some("1.10.0")), Launch::Quit(_)));
    assert_eq!(client.calls.get(), 0);

    assert_eq!(launch(&client, feed(), "1.0.0", None), Launch::Restart { path: app.path.clone(), version: "1.10.0".into() });
    assert_eq!(fs::read(&app.path).unwrap(), good);
}

#[test]
fn upgrade_only_a_recognised_installed_plugin() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("installed");
    fs::create_dir(&folder).unwrap();
    let src = dir.path().join("source");
    le_ext::examples::install(&src, &["ff-runs"]).unwrap();
    let src = src.join("ff-runs");
    let host = le_ext::Host::new(le_ext::Limits::default());
    let old = package::pack(&host, &src).unwrap();
    let manifest = src.join("plugin.toml");
    fs::write(&manifest, fs::read_to_string(&manifest).unwrap().replace("1.0.0", "1.1.0")).unwrap();
    let new = package::pack(&host, &src).unwrap();
    let client = Download::new(&new);
    let session = Session::default();
    let make = |hash: String| {
        let mut plugin = record(&new, "ltplugin", "1.1.0");
        plugin["id"] = json!("ff-runs");
        plugin["replaces"] = json!([hash]);
        verify(&json!({"schema":1, "editors":[], "plugins":[plugin]})).unwrap()
    };
    let feed = make(hex::encode(Sha256::digest(&old)));
    let run = |catalogue: &Catalogue| session.plugins(&client, catalogue, &folder, &mut vec![], &egui::Context::default()).unwrap();
    run(&feed);
    let path = folder.join("a.ltplugin");
    fs::write(&path, &old).unwrap();
    run(&make("0".repeat(64)));
    assert_eq!(client.calls.get(), 0);
    run(&feed);
    assert_eq!(fs::read(&path).unwrap(), new);
    assert_eq!(session.rescan.lock().unwrap().as_deref(), Some(folder.as_path()));
    run(&feed);
    assert_eq!(client.calls.get(), 1);
}

/// A download that takes ten minutes: a limit on the whole request ends it.
struct TenMinutes<'a>(&'a [u8]);
impl Source for TenMinutes<'_> {
    fn get(&self, _: &str, total: Option<Duration>) -> Result<Option<Box<dyn Read + Send>>, String> {
        if total.is_some_and(|limit| limit < Duration::from_secs(600)) {
            return Err("the request ran out of time".into());
        }
        Ok(Some(Box::new(Cursor::new(self.0.to_vec()))))
    }
}

#[test]
fn a_release_file_has_no_limit_on_the_whole_download() {
    let feed = verify(&editor(b"editor")).unwrap();
    let file = feed.editor("open", "windows-x86_64", "exe", "1.0.0").unwrap();
    let mut out = Vec::new();
    file.download(&TenMinutes(b"editor"), &mut out, || true).unwrap();
    assert_eq!(out, b"editor");
}

/// Longer than any of these tests: what takes this long never happens.
const NEVER: Duration = Duration::from_secs(600);
/// A test that expects to be given up on ends within this, however busy the
/// computer is, and well before [`NEVER`].
const SOON: Duration = Duration::from_secs(60);

/// A site on this computer. `/list` answers at once and keeps the connection,
/// `/trickle` sends forty bytes in four seconds, `/silent` stops after the first
/// one, `/mute` never answers, `/endless-header` never finishes answering and
/// `/crawl` sends ten bytes a second and never ends.
fn local_site() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            std::thread::spawn(move || serve(stream));
        }
    });
    address
}

fn serve(stream: TcpStream) -> Option<()> {
    let mut lines = BufReader::new(stream.try_clone().ok()?).lines();
    let mut stream = stream;
    loop {
        let request = lines.next()?.ok()?;
        while !lines.next()?.ok()?.is_empty() {}
        if request.contains("/mute") {
            std::thread::sleep(NEVER);
            return None;
        }
        if request.contains("/endless-header") {
            stream.write_all(b"HTTP/1.1 200 OK\r\nX-Slow: ").ok()?;
            for _ in 0..6000 {
                std::thread::sleep(Duration::from_millis(100));
                stream.write_all(b".").ok()?;
            }
            return None;
        }
        let length = if request.contains("/list") {
            4
        } else if request.contains("/crawl") {
            6000
        } else {
            40
        };
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n").ok()?;
        if request.contains("/list") {
            stream.write_all(b"list").ok()?;
        } else if request.contains("/trickle") || request.contains("/crawl") {
            for _ in 0..length {
                std::thread::sleep(Duration::from_millis(100));
                stream.write_all(b".").ok()?;
            }
        } else {
            stream.write_all(b".").ok()?;
            std::thread::sleep(NEVER);
            return None;
        }
    }
}

/// The real client, with short limits.
fn quick(silence: Duration, headers: Duration, floor: (u64, Duration)) -> catalogue::Client {
    catalogue::client(silence, headers, Floor { bytes: floor.0, window: floor.1 })
}

fn read_all(client: &catalogue::Client, url: &str, total: Option<Duration>) -> std::io::Result<usize> {
    let mut bytes = Vec::new();
    Source::get(client, url, total).map_err(std::io::Error::other)?.unwrap().read_to_end(&mut bytes)
}

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn a_slow_download_finishes_and_a_silent_one_is_given_up() {
    let site = local_site();
    let client = quick(3 * SECOND, NEVER, (0, NEVER));
    // Longer than the silence allowed, never silent for anything near that long.
    assert_eq!(read_all(&client, &format!("{site}/trickle"), None).unwrap(), 40);
    // The list keeps its limit on the whole request.
    assert!(read_all(&client, &format!("{site}/trickle"), Some(SECOND)).is_err());
    let since = std::time::Instant::now();
    assert!(read_all(&client, &format!("{site}/silent"), None).is_err());
    assert!(since.elapsed() < SOON, "waited {:?}", since.elapsed());
}

#[test]
fn a_download_after_the_list_still_has_its_silence_limit() {
    let site = local_site();
    let client = quick(SECOND, NEVER, (0, NEVER));
    assert_eq!(read_all(&client, &format!("{site}/list"), Some(SOON)).unwrap(), 4);
    let since = std::time::Instant::now();
    // No answer at all: on a kept connection ureq would wait for one for ever.
    assert!(Source::get(&client, &format!("{site}/mute"), None).is_err());
    assert!(since.elapsed() < SOON, "waited {:?}", since.elapsed());
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn only_old_staged_files_that_nothing_holds_open_are_removed() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let long_ago = std::time::SystemTime::now() - Duration::from_secs(3 * 24 * 60 * 60);
    let make = |name: &str, old: bool| {
        let path = dir.path().join(name);
        fs::write(&path, "x").unwrap();
        if old {
            fs::File::options().write(true).open(&path).unwrap().set_modified(long_ago).unwrap();
        }
        path
    };
    let left = make(".tmpAb12Cd", true);
    let fresh = make(".tmpNew123", false);
    let held = make(".tmpHeld12", true);
    let writer = fs::File::options().write(true).share_mode(7).open(&held).unwrap();
    let others: Vec<_> =
        ["LlandowEditor.exe", "LlandowEditor.exe.llandow-previous", ".tmpAb12Cd.txt", ".tmpshort", "tmpAb12Cd", ".tmp-b12Cd"]
            .iter()
            .map(|name| make(name, true))
            .collect();
    fs::create_dir(dir.path().join(".tmpFolder")).unwrap();
    install::remove_stale_stages(dir.path());
    assert!(!left.exists());
    assert!(fresh.exists() && held.exists() && dir.path().join(".tmpFolder").exists());
    assert!(others.iter().all(|path| path.exists()), "{others:?}");
    drop(writer);

    // The program's own folder is only swept by the editor installed in it.
    let elsewhere = tempfile::tempdir().unwrap();
    let left = make(".tmpAb12Cd", true);
    let home = dir.path().join("LlandowEditor.exe");
    install::remove_installed_stages(&elsewhere.path().join("portable.exe"), &home);
    assert!(left.exists());
    install::remove_installed_stages(&home, &home);
    assert!(!left.exists());
}

/// A release file of `size` dots on the site.
fn dots(url: String, size: usize) -> catalogue::File {
    let sha256 = hex::encode(Sha256::digest(vec![b'.'; size]));
    catalogue::File { version: "1.0.0".into(), sha256, size: size as u64, url }
}

#[test]
fn a_trickle_below_the_speed_floor_is_given_up_and_a_steady_download_is_not() {
    let site = local_site();
    // Never silent for long, ten bytes a second: below a hundred a second.
    let client = quick(NEVER, NEVER, (100, SECOND));
    let since = std::time::Instant::now();
    let error = dots(format!("{site}/crawl"), 6000).download(&client, Vec::new(), || true).unwrap_err();
    assert!(error.contains("too slow"), "{error}");
    assert!(since.elapsed() < SOON, "waited {:?}", since.elapsed());

    // Four seconds, with a window that ends after three.
    let client = quick(NEVER, NEVER, (1, 3 * SECOND));
    let mut out = Vec::new();
    dots(format!("{site}/trickle"), 40).download(&client, &mut out, || true).unwrap();
    assert_eq!(out, [b'.'; 40]);
}

#[test]
fn headers_that_never_complete_are_given_up_at_the_total_limit() {
    let site = local_site();
    let client = quick(NEVER, SECOND, (0, NEVER));
    let since = std::time::Instant::now();
    assert!(Source::get(&client, &format!("{site}/endless-header"), None).is_err());
    assert!(since.elapsed() < SOON, "waited {:?}", since.elapsed());
}

/// A body that hands over what it has and then neither goes on nor ends. TLS
/// returns nothing until a whole record is there, however long its bytes take
/// to trickle in.
struct Stuck(&'static [u8]);
impl Source for Stuck {
    fn get(&self, _: &str, _: Option<Duration>) -> Result<Option<Box<dyn Read + Send>>, String> {
        struct Never;
        impl Read for Never {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(NEVER);
                Ok(0)
            }
        }
        Ok(Some(Box::new(Cursor::new(self.0).chain(Never))))
    }

    fn floor(&self) -> Floor {
        Floor { bytes: 1, window: Duration::from_millis(300) }
    }

    fn list_limit(&self) -> Duration {
        Duration::from_millis(300)
    }
}

#[test]
fn the_speed_floor_holds_while_a_read_is_still_waiting() {
    let since = std::time::Instant::now();
    assert!(dots(String::new(), 10).download(&Stuck(b""), Vec::new(), || true).is_err());
    assert!(since.elapsed() < SOON, "waited {:?}", since.elapsed());
}

#[test]
fn a_download_that_has_arrived_whole_does_not_wait_for_ever_for_its_end() {
    let since = std::time::Instant::now();
    assert!(dots(String::new(), 10).download(&Stuck(b".........."), Vec::new(), || true).is_err());
    assert!(since.elapsed() < SOON, "waited {:?}", since.elapsed());
}

/// Answers late, and then sends a byte at a time and never ends.
struct Drip(Duration);
impl Source for Drip {
    fn get(&self, _: &str, _: Option<Duration>) -> Result<Option<Box<dyn Read + Send>>, String> {
        struct Byte;
        impl Read for Byte {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(Duration::from_millis(20));
                out[0] = b'.';
                Ok(1)
            }
        }
        std::thread::sleep(self.0);
        Ok(Some(Box::new(Byte)))
    }

    fn list_limit(&self) -> Duration {
        SECOND
    }
}

#[test]
fn a_signed_list_has_one_limit_for_the_answer_and_the_whole_body() {
    let since = std::time::Instant::now();
    for error in [
        catalogue::fetch_bytes(&Stuck(b"{"), "list").unwrap_err(),
        catalogue::fetch_bytes(&Drip(Duration::ZERO), "list").unwrap_err(),
        // The answer has used up the time, so nothing is left for the body.
        catalogue::fetch_bytes(&Drip(SECOND), "list").unwrap_err(),
    ] {
        assert!(error.contains("update list"), "{error}");
    }
    assert!(since.elapsed() < SOON, "waited {:?}", since.elapsed());
    assert_eq!(catalogue::https().list_limit(), Duration::from_secs(10));

    // A whole list is returned, and one that is too long is cut off as before.
    struct Whole(usize);
    impl Source for Whole {
        fn get(&self, _: &str, _: Option<Duration>) -> Result<Option<Box<dyn Read + Send>>, String> {
            Ok(Some(Box::new(Cursor::new(vec![b' '; self.0]))))
        }
    }
    let max = catalogue::MAX_FEED as usize;
    for (sent, kept) in [(0, 0), (100_000, 100_000), (max, max), (max + 9, max + 1)] {
        assert_eq!(catalogue::fetch_bytes(&Whole(sent), "list").unwrap().unwrap().len(), kept);
    }
}

#[test]
#[ignore = "explicit public HTTPS smoke test"]
fn live_catalogue() {
    Catalogue::fetch(&catalogue::https()).unwrap();
}
