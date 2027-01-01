//! The publisher keeps a signed, ordered list of binary extensions on the
//! update site. Each entry is bound to the exact host it was compiled with.
//! Every entry for this host is downloaded in list order, and the complete
//! signed list is rechecked offline before anything is loaded.
use super::{ExtensionFactory, Session, Source, catalogue, install, native};
use le_core::limits::MAX_SMALL_FILE_BYTES;
use le_core::project::fsio::{atomic_write, read_bounded};
use le_core::userfile;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Mutex;
use tempfile::NamedTempFile;

fn hash(path: &Path) -> io::Result<String> {
    let mut h = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut h)?;
    Ok(hex::encode(h.finalize()))
}

fn host_hash(exe: &Path) -> Result<&'static str, String> {
    static HOST: std::sync::OnceLock<Result<String, String>> = std::sync::OnceLock::new();
    HOST.get_or_init(|| hash(exe).map_err(|e| e.to_string())).as_deref().map_err(Clone::clone)
}

/// The folder under the settings folder that holds the downloads and the signed list.
const CACHE: &str = "extensions";
/// The signed list. Editors before 0.0.5 read `latest.json`, which holds one extension for each editor.
const LIST: &str = "list.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Releases {
    schema: u32,
    extensions: Vec<Binding>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    /// The extension's own identifier, as its factory reports it.
    id: String,
    target: String,
    editor_version: String,
    editor_sha256: String,
    #[serde(flatten)]
    file: catalogue::File,
}

fn identifier(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
        && !id.ends_with('-')
}

/// This host's extensions, in the publisher's order.
fn releases(bytes: &[u8], pin: &[u8], host: &str) -> Result<Vec<(String, catalogue::File)>, String> {
    let feed: Releases = catalogue::authenticated(bytes, pin)?;
    let mut seen = BTreeSet::new();
    let root = format!("{}/extensions", catalogue::ROOT);
    if feed.schema != 2
        || !feed.extensions.iter().all(|e| {
            e.target == "windows-x86_64"
                && identifier(&e.id)
                && catalogue::digest(&e.editor_sha256)
                && semver::Version::parse(&e.editor_version).is_ok_and(|v| v.pre.is_empty() && v.build.is_empty())
                && e.file.valid(&root, "dll", catalogue::MAX_EDITOR)
                && seen.insert((&e.id, &e.editor_sha256))
        })
    {
        return Err("Invalid extension release list.".into());
    }
    Ok(feed
        .extensions
        .into_iter()
        .filter(|e| e.editor_sha256 == host && e.editor_version == crate::BUILD)
        .map(|e| (e.id, e.file))
        .collect())
}

fn receipt(dir: &Path, pin: &[u8], host: &str) -> Result<Vec<(String, catalogue::File)>, String> {
    releases(&signed_list(dir)?, pin, host)
}

/// The list as it was accepted, still to be verified.
fn signed_list(dir: &Path) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    fs::File::open(dir.join("receipt.json"))
        .and_then(|f| f.take(catalogue::MAX_FEED + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    Ok(data)
}

/// What a launch of this editor may load, in list order: what the receipt names,
/// without the builds the kept versions rule out. The two differ after a stop
/// between writing them, and when another editor stored an older list.
fn offered(dir: &Path, pin: &[u8], host: &str) -> Result<Vec<(String, catalogue::File)>, String> {
    let kept = kept(dir, host);
    Ok(receipt(dir, pin, host)?.into_iter().filter(|(id, file)| !refused(&kept, id, file)).collect())
}

// The loaded libraries live for the process lifetime. A later repair must
// never register another copy of a factory previously offered at launch.
static LOADED: Mutex<bool> = Mutex::new(false);

/// Every cached extension for this host that still matches the signed list,
/// in list order. One that fails its checks is left out; the rest still load.
pub(super) fn load(root: &Path) -> Result<Vec<Box<dyn ExtensionFactory>>, String> {
    let mut loaded = LOADED.lock().unwrap();
    if *loaded {
        return Err("The extensions have already been offered.".into());
    }
    let dir = root.join(CACHE);
    if !dir.join("receipt.json").is_file() {
        return Err("No cached extensions.".into());
    }
    let host = host_hash(&std::env::current_exe().map_err(|e| e.to_string())?)?;
    let mut factories = Vec::new();
    for (id, file) in offered(&dir, &catalogue::key()?, host)? {
        if let Ok(factory) = native::load(&dir.join(format!("{}.dll", file.sha256)), &file.sha256)
            && factory.info().id == id
            && factory.info().version == file.version
        {
            factories.push(factory);
        }
    }
    *loaded = !factories.is_empty();
    Ok(factories)
}

#[derive(PartialEq, Debug)]
pub(super) enum Change {
    None,
    First,
    Updated,
}

/// The highest version each editor build accepted of each extension, kept beside
/// the receipt. The receipt alone forgets a build once the publisher withdraws
/// it, and when another editor of this Windows user stores a list. An entry on
/// the list is for one editor build, so one build's versions say nothing about
/// another's.
const HIGHEST: &str = "accepted-versions.json";
/// A per-user file (`le_core::userfile`); see `docs/PROJECT-FORMAT.md`.
const HIGHEST_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HighestFile {
    schema_version: u32,
    /// By the SHA-256 of the editor's executable, then by extension.
    editors: BTreeMap<String, BTreeMap<String, Kept>>,
}

#[derive(Serialize, Deserialize)]
struct Kept {
    version: String,
    /// A later list took it away, so this version must not return either.
    withdrawn: bool,
}

/// The kept versions of one editor build.
type Highest = BTreeMap<String, (semver::Version, bool)>;

/// `None` when the bytes cannot be read as the kept versions.
fn parse_highest(bytes: &[u8]) -> Option<BTreeMap<String, Highest>> {
    if userfile::older_than(bytes, HIGHEST_VERSION) {
        return None;
    }
    let file: HighestFile = serde_json::from_slice(bytes).ok()?;
    let version = |kept: Kept| Some((semver::Version::parse(&kept.version).ok()?, kept.withdrawn));
    let editor = |ids: BTreeMap<String, Kept>| ids.into_iter().map(|(id, kept)| Some((id, version(kept)?))).collect::<Option<Highest>>();
    file.editors.into_iter().map(|(host, ids)| Some((host, editor(ids)?))).collect()
}

/// This editor's kept versions. A file that is missing or cannot be read leaves
/// the receipt as the only record.
fn kept(dir: &Path, host: &str) -> Highest {
    let editors = read_bounded(&dir.join(HIGHEST), MAX_SMALL_FILE_BYTES).ok().and_then(|bytes| parse_highest(&bytes));
    editors.and_then(|mut editors| editors.remove(host)).unwrap_or_default()
}

/// The kept versions, raised to what the receipt names.
fn raised(mut highest: Highest, receipt: &[(String, catalogue::File)]) -> Highest {
    for (id, file) in receipt {
        if let Ok(version) = semver::Version::parse(&file.version)
            && highest.get(id).is_none_or(|(kept, _)| version > *kept)
        {
            highest.insert(id.clone(), (version, false));
        }
    }
    highest
}

/// The kept versions once this list is accepted. Everything it does not name is
/// withdrawn, whether or not the last receipt still named it.
fn accept(mut highest: Highest, list: &[(String, catalogue::File)]) -> Result<Highest, String> {
    for (_, withdrawn) in highest.values_mut() {
        *withdrawn = true;
    }
    for (id, file) in list {
        highest.insert(id.clone(), (semver::Version::parse(&file.version).map_err(|e| e.to_string())?, false));
    }
    Ok(highest)
}

/// Write this editor's kept versions and leave the other editors' as they are.
fn remember(dir: &Path, host: &str, highest: &Highest) -> Result<(), String> {
    let path = dir.join(HIGHEST);
    userfile::before_overwrite_checked(&path, HIGHEST_VERSION, |b| parse_highest(b).is_some()).map_err(|e| e.to_string())?;
    let mut editors = match read_bounded(&path, MAX_SMALL_FILE_BYTES) {
        Ok(bytes) => parse_highest(&bytes).unwrap_or_default(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
        // Written now, it would lose what the other editors keep.
        Err(e) => return Err(e.to_string()),
    };
    editors.insert(host.to_owned(), highest.clone());
    let kept = |(id, (version, withdrawn)): (String, (semver::Version, bool))| (id, Kept { version: version.to_string(), withdrawn });
    let editors = editors.into_iter().map(|(host, ids)| (host, ids.into_iter().map(kept).collect())).collect();
    let json = serde_json::to_vec_pretty(&HighestFile { schema_version: HIGHEST_VERSION, editors }).map_err(|e| e.to_string())?;
    atomic_write(&path, &json).map_err(|e| e.to_string())
}

/// Whether the kept versions rule this build out: one below the kept version,
/// or the withdrawn one again.
fn refused(kept: &Highest, id: &str, file: &catalogue::File) -> bool {
    kept.get(id).is_some_and(|(kept, withdrawn)| {
        semver::Version::parse(&file.version).ok().is_none_or(|offered| offered < *kept || (*withdrawn && offered == *kept))
    })
}

/// What to fetch from a list, given the list that was last accepted and the
/// highest versions kept. `None` when the kept versions refuse any entry: a
/// replayed list must never bring back an earlier build.
fn wanted<'a>(
    list: &'a [(String, catalogue::File)],
    previous: &[(String, catalogue::File)],
    highest: &Highest,
    intact: impl Fn(&catalogue::File) -> bool,
) -> Option<Vec<&'a catalogue::File>> {
    let version = |f: &catalogue::File| semver::Version::parse(&f.version).ok();
    let mut fetch = Vec::new();
    for (id, file) in list {
        if refused(highest, id, file) {
            return None;
        }
        match previous.iter().find(|(old, _)| old == id) {
            Some((_, old)) if old.sha256 != file.sha256 && version(file) <= version(old) => return None,
            _ if intact(file) => {}
            _ => fetch.push(file),
        }
    }
    Some(fetch)
}

pub(super) fn sync(session: &Session, root: &Path, exe: &Path, client: &impl Source) -> Result<Change, String> {
    discover(session, root, host_hash(exe)?, client, &catalogue::key()?).map(|change| settled(change, *LOADED.lock().unwrap()))
}

/// A new extension cannot join the ones this launch already loaded.
fn settled(change: Change, loaded: bool) -> Change {
    if change == Change::First && loaded { Change::Updated } else { change }
}

/// What a check that began before the extensions were loaded means once they
/// are. `in_use`: what it cached was in place by then, so those builds loaded.
pub(super) fn after_launch(change: Result<Change, String>, in_use: bool) -> Result<Change, String> {
    after(change, in_use, *LOADED.lock().unwrap())
}

fn after(change: Result<Change, String>, in_use: bool, loaded: bool) -> Result<Change, String> {
    change.map(|change| match change {
        // Nothing waits for a restart: this launch is running the new build.
        Change::Updated if in_use => Change::None,
        change if in_use => change,
        change => settled(change, loaded),
    })
}

/// Remove what stopped and earlier checks left in the cache. The caller holds
/// the update lock, so no other editor is filling it.
pub(super) fn sweep(root: &Path) {
    if let Ok(pin) = catalogue::key() {
        clear(root, &pin);
    }
}

fn clear(root: &Path, pin: &[u8]) {
    let dir = root.join(CACHE);
    install::remove_stale_stages(&dir);
    // Without a list that can be trusted, nothing says which builds are unused.
    let Ok(feed) = signed_list(&dir).and_then(|data| catalogue::authenticated::<Releases>(&data, pin)) else { return };
    let Ok(entries) = fs::read_dir(&dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(sha256) = name.to_str().and_then(|name| name.strip_suffix(".dll")).filter(|hash| catalogue::digest(hash)) else {
            continue;
        };
        // Any editor's entry counts, not only this one's.
        if feed.schema == 2 && !feed.extensions.iter().any(|e| e.file.sha256 == sha256) {
            // Windows keeps a build that another editor has loaded.
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn discover(session: &Session, root: &Path, host: &str, client: &impl Source, pin: &[u8]) -> Result<Change, String> {
    if !session.active() {
        return Err("Update cancelled.".into());
    }
    let url = format!("{}/extensions/{LIST}", catalogue::ROOT);
    let Some(signed_feed) = catalogue::fetch_bytes(client, &url)? else { return Ok(Change::None) };
    let list = releases(&signed_feed, pin, host)?;
    if !session.active() {
        return Err("Update cancelled.".into());
    }
    let dir = root.join(CACHE);
    let old = receipt(&dir, pin, host).unwrap_or_default();
    let path = |file: &catalogue::File| dir.join(format!("{}.dll", file.sha256));
    let on_disk = kept(&dir, host);
    let highest = raised(on_disk.clone(), &old);
    let Some(fetch) = wanted(&list, &old, &highest, |file| hash(&path(file)).is_ok_and(|h| h == file.sha256)) else {
        return Ok(Change::None);
    };
    let same = |a: &[(String, catalogue::File)], b: &[(String, catalogue::File)]| {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.0 == y.0 && x.1.sha256 == y.1.sha256)
    };
    // A list with nothing for this editor is still written when the last one had
    // something: that is how the publisher withdraws a build.
    let accepted = accept(highest.clone(), &list)?;
    if fetch.is_empty() && same(&list, &old) {
        // Another editor can have stored this list, and a stop can have come
        // before the kept versions were written. They are brought up to date here.
        if accepted != on_disk {
            let _guard = session.installing.lock().unwrap();
            remember(&dir, host, &accepted)?;
        }
        return Ok(Change::None);
    }
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if !fetch.is_empty() {
        session.fetching.store(true, std::sync::atomic::Ordering::Release);
    }
    // In the publisher's order, so the first on the list is the first to arrive.
    let mut staged = Vec::new();
    for file in &fetch {
        let mut temp = NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
        file.download(client, &mut temp, || session.active())?;
        temp.as_file().sync_all().map_err(|e| e.to_string())?;
        staged.push((temp, path(file)));
    }
    let _guard = session.installing.lock().unwrap();
    if !session.active() {
        return Err("Update cancelled.".into());
    }
    for (temp, to) in staged {
        temp.persist(to).map_err(|e| e.to_string())?;
    }
    // Two files, and a stop can come between them. `offered` loads only what both allow.
    //
    // - The list takes a build away: the kept versions first. After a stop the
    //   receipt still names the build, but it is kept as withdrawn and does not
    //   load. The other way round, an older list served next could bring it back.
    //   An update to another build on the same list then waits for the next check.
    // - The list only adds or raises: the receipt first. After a stop the new
    //   build loads and the kept versions are raised to it. The other way round,
    //   the old build would be below the kept version and nothing would load.
    //
    // The next check that accepts a list completes the other file. The receipt is
    // written even when the kept versions cannot be, or a withdrawn build would
    // load at every start. The receipt is then the only record, as it is when the
    // kept versions cannot be read, and the failure is reported.
    let store_receipt = || -> Result<(), String> {
        let mut signed = NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
        signed.write_all(&signed_feed).and_then(|()| signed.as_file().sync_all()).map_err(|e| e.to_string())?;
        signed.persist(dir.join("receipt.json")).map(drop).map_err(|e| e.to_string())
    };
    let takes_away = highest.iter().any(|(id, (_, gone))| !gone && !list.iter().any(|(listed, _)| listed == id));
    let remembered = if takes_away {
        let remembered = remember(&dir, host, &accepted);
        store_receipt()?;
        remembered
    } else {
        store_receipt()?;
        remember(&dir, host, &accepted)
    };
    session.stored.store(true, std::sync::atomic::Ordering::Release);
    remembered.map_err(|e| format!("The accepted extension versions could not be saved. {e}"))?;
    // A build that replaces one in use here waits for the next launch.
    let replaces = |file: &catalogue::File| {
        list.iter().any(|(id, f)| f.sha256 == file.sha256 && old.iter().any(|(was, o)| was == id && o.sha256 != f.sha256))
    };
    Ok(if fetch.is_empty() {
        Change::None
    } else if fetch.iter().all(|file| replaces(file)) {
        Change::Updated
    } else {
        Change::First
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::sign;
    use super::*;
    use serde_json::{Value, json};
    use std::cell::{Cell, RefCell};
    use std::io::Cursor;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    const DLL: &[u8] = b"fixture only";
    const SECOND: &[u8] = b"another fixture";
    const LATER: &[u8] = b"a build published since the last run";

    fn entry(host: &str, id: &str, version: &str, dll: &[u8]) -> Value {
        let hash = hex::encode(Sha256::digest(dll));
        json!({
            "id":id,"editor_sha256":host,"editor_version":crate::BUILD,"target":"windows-x86_64",
            "version":version,"size":dll.len(),"sha256":hash,
            "url":format!("{}/extensions/files/{hash}.dll",catalogue::ROOT)
        })
    }

    fn payload(host: &str) -> Value {
        json!({"schema":2,"extensions":[entry(host, "first-extension", "0.1.2", DLL)]})
    }

    #[derive(Default)]
    struct Site<'a> {
        feed: Option<Vec<u8>>,
        files: Vec<&'static [u8]>,
        fetched: RefCell<Vec<String>>,
        downloads: Cell<usize>,
        requests: Cell<usize>,
        cancel: Option<&'a Session>,
        fail: bool,
        /// How long the site takes to answer for the list, and for a build.
        slow: (Duration, Duration),
    }

    impl Source for Site<'_> {
        fn get(&self, url: &str, _: Option<Duration>) -> Result<Option<Box<dyn Read + Send>>, String> {
            self.requests.set(self.requests.get() + 1);
            if url == format!("{}/extensions/list.json", catalogue::ROOT) {
                std::thread::sleep(self.slow.0);
                let Some(bytes) = &self.feed else { return Ok(None) };
                return Ok(Some(Box::new(Cursor::new(bytes.clone()))));
            }
            let file = [DLL]
                .iter()
                .chain(&self.files)
                .find(|f| url == format!("{}/extensions/files/{}.dll", catalogue::ROOT, hex::encode(Sha256::digest(f))));
            let file = *file.unwrap_or_else(|| panic!("unexpected request {url}"));
            std::thread::sleep(self.slow.1);
            self.fetched.borrow_mut().push(hex::encode(Sha256::digest(file)));
            self.downloads.set(self.downloads.get() + 1);
            if let Some(s) = self.cancel {
                s.cancelled.store(true, Ordering::Release);
            }
            if self.fail {
                return Err("Download interrupted".into());
            }
            Ok(Some(Box::new(Cursor::new(file))))
        }
    }

    #[test]
    fn first_discovery_caches_a_verified_receipt_and_never_reoffers_an_intact_download() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(CACHE);
        let host = "b".repeat(64);
        let (bytes, pin) = sign(&payload(&host));
        let client = Site { feed: Some(bytes), ..Site::default() };
        let check = || discover(&Session::default(), root.path(), &host, &client, &pin).unwrap();
        assert_eq!(check(), Change::First);
        let cached = receipt(&dir, &pin, &host).unwrap();
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].0, "first-extension");
        assert_eq!(fs::read(dir.join(format!("{}.dll", cached[0].1.sha256))).unwrap(), DLL);
        assert_eq!(check(), Change::None);
        assert_eq!(client.downloads.get(), 1);
        assert!(receipt(&dir, &pin, &"0".repeat(64)).unwrap().is_empty());
        assert!(receipt(&dir, &[1; 32], &host).is_err());
    }

    #[test]
    fn every_extension_on_the_list_for_this_editor_is_downloaded_in_list_order() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(CACHE);
        let host = "d".repeat(64);
        let other = "e".repeat(64);
        let list = |entries: Vec<Value>| sign(&json!({"schema":2,"extensions":entries}));
        let (bytes, pin) = list(vec![entry(&other, "first-extension", "9.9.9", SECOND), entry(&host, "first-extension", "0.1.2", DLL)]);
        let mut client = Site { feed: Some(bytes), files: vec![SECOND], ..Site::default() };
        let check = |client: &Site<'_>| discover(&Session::default(), root.path(), &host, client, &pin).unwrap();
        assert_eq!(check(&client), Change::First);
        assert_eq!(client.downloads.get(), 1, "another editor's build is left on the site");

        // The publisher adds a second extension: only the new one is fetched.
        client.feed = Some(list(vec![entry(&host, "first-extension", "0.1.2", DLL), entry(&host, "second-extension", "1.0.0", SECOND)]).0);
        assert_eq!(check(&client), Change::First);
        assert_eq!(client.downloads.get(), 2);
        let ids: Vec<String> = receipt(&dir, &pin, &host).unwrap().into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, ["first-extension", "second-extension"]);
        assert_eq!(check(&client), Change::None);

        // A fresh installation takes both, the first on the list first.
        let fresh = tempfile::tempdir().unwrap();
        client.fetched.borrow_mut().clear();
        assert_eq!(discover(&Session::default(), fresh.path(), &host, &client, &pin).unwrap(), Change::First);
        assert_eq!(*client.fetched.borrow(), [hex::encode(Sha256::digest(DLL)), hex::encode(Sha256::digest(SECOND))]);

        // A newer build of one waits for a restart; an older list is ignored.
        const NEWER: &[u8] = b"a newer fixture";
        client.files.push(NEWER);
        client.feed =
            Some(list(vec![entry(&host, "first-extension", "0.1.3", NEWER), entry(&host, "second-extension", "1.0.0", SECOND)]).0);
        assert_eq!(check(&client), Change::Updated);
        client.feed = Some(list(vec![entry(&host, "first-extension", "0.1.2", DLL), entry(&host, "second-extension", "1.0.0", SECOND)]).0);
        assert_eq!(check(&client), Change::None);
        assert_eq!(receipt(&dir, &pin, &host).unwrap()[0].1.version, "0.1.3");
    }

    /// A launch: version 0.1.2 is cached from the last run, the publisher has
    /// since released 0.1.3, and the check runs before the extensions load.
    struct Launch {
        root: tempfile::TempDir,
        session: std::sync::Arc<Session>,
        pin: Vec<u8>,
        took: Duration,
    }

    const HOST: &str = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";

    impl Launch {
        fn new(slow: (Duration, Duration), list: Duration, download: Duration) -> Self {
            let root = tempfile::tempdir().unwrap();
            let (cached, pin) = sign(&payload(HOST));
            let last_run = Site { feed: Some(cached), ..Site::default() };
            assert_eq!(discover(&Session::default(), root.path(), HOST, &last_run, &pin).unwrap(), Change::First);
            let feed = sign(&json!({"schema":2,"extensions":[entry(HOST, "first-extension", "0.1.3", LATER)]})).0;
            let session = std::sync::Arc::new(Session::default());
            let (folder, key) = (root.path().to_owned(), pin.clone());
            let begun = std::time::Instant::now();
            session.check_early(list, download, move |session| {
                discover(session, &folder, HOST, &Site { feed: Some(feed), files: vec![LATER], slow, ..Site::default() }, &key)
            });
            Self { root, session, pin, took: begun.elapsed() }
        }

        /// The version the extensions would load as, were they loaded now.
        fn cached(&self) -> String {
            let dir = self.root.path().join(CACHE);
            let list = receipt(&dir, &self.pin, HOST).unwrap();
            assert_eq!(hash(&dir.join(format!("{}.dll", list[0].1.sha256))).unwrap(), list[0].1.sha256);
            list[0].1.version.clone()
        }

        /// Loads the extensions, then lets the check end: whether its builds were in place by then, and what it found.
        fn finish(self) -> (bool, Result<Change, String>, String) {
            let _ = self.session.cached_extensions();
            let early = self.session.early.lock().unwrap().take().unwrap();
            let found = early.check.join().unwrap();
            (early.in_use, found, self.cached())
        }
    }

    #[test]
    fn a_build_published_since_the_last_run_is_the_one_this_launch_loads() {
        let ms = Duration::from_millis;
        let launch = Launch::new((ms(0), ms(0)), ms(60_000), ms(60_000));
        assert_eq!(launch.cached(), "0.1.3", "cached before the extensions are loaded");
        assert_eq!(launch.finish(), (true, Ok(Change::Updated), "0.1.3".into()));
        // It is the build in use, so nothing asks for a restart.
        assert_eq!(after(Ok(Change::Updated), true, true), Ok(Change::None));
    }

    #[test]
    fn a_build_being_downloaded_is_waited_for_longer_than_the_list() {
        let ms = Duration::from_millis;
        // Long enough for a busy test run to reach the download inside the first wait.
        let launch = Launch::new((ms(0), ms(6000)), ms(5000), ms(60_000));
        assert!(launch.took >= ms(6000), "{:?}", launch.took);
        assert_eq!(launch.finish(), (true, Ok(Change::Updated), "0.1.3".into()));
    }

    #[test]
    fn a_slow_site_does_not_hold_the_launch_and_its_build_waits_for_a_restart() {
        let ms = Duration::from_millis;
        for slow in [(ms(6000), ms(0)), (ms(0), ms(6000))] {
            // The second is a download that outlasts even the longer wait.
            let launch = Launch::new(slow, ms(100), ms(100));
            assert!(launch.took < ms(5000), "the launch went on without the site, after {:?}", launch.took);
            assert_eq!(launch.cached(), "0.1.2", "the build from the last run loads");
            // The check carries on behind the open editor and the build is ready for next time.
            assert_eq!(launch.finish(), (false, Ok(Change::Updated), "0.1.3".into()));
        }
        assert_eq!(after(Ok(Change::Updated), false, true), Ok(Change::Updated));
    }

    #[test]
    fn what_an_early_check_found_is_reported_for_what_this_launch_runs() {
        // A first download that arrived in time is announced, and is already running.
        assert_eq!(after(Ok(Change::First), true, true), Ok(Change::First));
        // One that arrived late is offered now, unless others were loaded at launch.
        assert_eq!(after(Ok(Change::First), false, false), Ok(Change::First));
        assert_eq!(after(Ok(Change::First), false, true), Ok(Change::Updated));
        for in_use in [true, false] {
            assert_eq!(after(Ok(Change::None), in_use, true), Ok(Change::None));
            assert_eq!(after(Err("The update site is unavailable.".into()), in_use, true), Err("The update site is unavailable.".into()));
        }
    }

    #[test]
    fn missing_forged_failed_or_cancelled_releases_do_not_install_a_factory() {
        let root = tempfile::tempdir().unwrap();
        let host = "a".repeat(64);
        let (bytes, pin) = sign(&payload(&host));
        let session = Session::default();
        let mut site = Site::default();
        let check = |site: &Site<'_>| discover(&session, root.path(), &host, site, &pin);
        assert_eq!(check(&site).unwrap(), Change::None);
        site.feed = Some(String::from_utf8(bytes.clone()).unwrap().replace("0.1.2", "0.1.3").into_bytes());
        assert!(check(&site).is_err());
        assert_eq!(site.downloads.get(), 0);
        site.feed = Some(bytes);
        site.fail = true;
        assert!(check(&site).is_err());
        site.fail = false;
        site.cancel = Some(&session);
        assert!(check(&site).is_err());
        assert_eq!(site.downloads.get(), 2);
        let calls = site.requests.get();
        assert!(check(&site).is_err());
        assert_eq!(site.requests.get(), calls);
        assert_eq!(fs::read_dir(root.path().join(CACHE)).unwrap().count(), 0);
    }

    #[test]
    fn a_signed_list_with_nothing_for_this_editor_withdraws_the_cached_extensions() {
        let host = "9".repeat(64);
        // Nothing at all, or only another editor's build.
        for left in [vec![], vec![entry(&"8".repeat(64), "first-extension", "0.1.2", DLL)]] {
            let root = tempfile::tempdir().unwrap();
            let (cached, pin) = sign(&payload(&host));
            let mut client = Site { feed: Some(cached), ..Site::default() };
            let check = |client: &Site<'_>| discover(&Session::default(), root.path(), &host, client, &pin).unwrap();
            assert_eq!(check(&client), Change::First);
            client.feed = Some(sign(&json!({"schema":2,"extensions":left})).0);
            assert_eq!(check(&client), Change::None);
            assert!(receipt(&root.path().join(CACHE), &pin, &host).unwrap().is_empty(), "the withdrawn build would still load");
            assert_eq!(client.downloads.get(), 1);
        }
    }

    #[test]
    fn a_list_that_cannot_be_fetched_leaves_the_cached_extensions() {
        struct Offline;
        impl Source for Offline {
            fn get(&self, _: &str, _: Option<Duration>) -> Result<Option<Box<dyn Read + Send>>, String> {
                Err("offline".into())
            }
        }
        let root = tempfile::tempdir().unwrap();
        let host = "7".repeat(64);
        let (cached, pin) = sign(&payload(&host));
        let client = Site { feed: Some(cached), ..Site::default() };
        assert_eq!(discover(&Session::default(), root.path(), &host, &client, &pin).unwrap(), Change::First);
        assert!(discover(&Session::default(), root.path(), &host, &Offline, &pin).is_err());
        assert_eq!(discover(&Session::default(), root.path(), &host, &Site::default(), &pin).unwrap(), Change::None);
        assert_eq!(receipt(&root.path().join(CACHE), &pin, &host).unwrap().len(), 1);
    }

    #[test]
    fn a_cached_build_no_list_names_is_removed() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(CACHE);
        let host = "6".repeat(64);
        let other = "5".repeat(64);
        // The list also names a build for another editor, which stays.
        let list = json!({"schema":2,"extensions":[
            entry(&host, "first-extension", "0.1.2", DLL),
            entry(&other, "first-extension", "0.1.2", SECOND)
        ]});
        let (bytes, pin) = sign(&list);
        let client = Site { feed: Some(bytes), ..Site::default() };
        assert_eq!(discover(&Session::default(), root.path(), &host, &client, &pin).unwrap(), Change::First);
        let name = |dll: &[u8]| dir.join(format!("{}.dll", hex::encode(Sha256::digest(dll))));
        fs::write(name(SECOND), SECOND).unwrap();
        fs::write(name(LATER), LATER).unwrap();
        fs::write(dir.join("notes.dll"), "not one of ours").unwrap();
        fs::write(dir.join(format!("{}.DLL.bak", "a".repeat(64))), "nor this").unwrap();

        // Without a list that can be trusted, nothing says what is unused.
        clear(root.path(), &[1; 32]);
        assert!(name(LATER).exists());

        clear(root.path(), &pin);
        assert!(!name(LATER).exists());
        assert!(name(DLL).exists() && name(SECOND).exists());
        assert!(dir.join("notes.dll").exists() && dir.join(format!("{}.DLL.bak", "a".repeat(64))).exists());
        assert_eq!(receipt(&dir, &pin, &host).unwrap().len(), 1);
    }

    /// One check of a signed list offering these builds of the first extension.
    fn offer(root: &Path, host: &str, builds: &[(&str, &[u8])]) -> Change {
        try_offer(root, host, builds).unwrap()
    }

    fn try_offer(root: &Path, host: &str, builds: &[(&str, &[u8])]) -> Result<Change, String> {
        let entries: Vec<Value> = builds.iter().map(|(version, dll)| entry(host, "first-extension", version, dll)).collect();
        let (bytes, pin) = sign(&json!({"schema":2,"extensions":entries}));
        let client = Site { feed: Some(bytes), files: vec![SECOND, LATER], ..Site::default() };
        discover(&Session::default(), root, host, &client, &pin)
    }

    /// The versions the stored list names for this editor.
    fn accepted(root: &Path, host: &str) -> Vec<String> {
        let (_, pin) = sign(&payload(host));
        receipt(&root.join(CACHE), &pin, host).unwrap().into_iter().map(|(_, file)| file.version).collect()
    }

    #[test]
    fn a_withdrawn_build_and_older_ones_cannot_come_back() {
        let root = tempfile::tempdir().unwrap();
        let host = "4".repeat(64);
        assert_eq!(offer(root.path(), &host, &[("0.1.3", SECOND)]), Change::First);
        offer(root.path(), &host, &[]);
        for (version, dll) in [("0.1.2", DLL), ("0.1.3", SECOND)] {
            assert_eq!(offer(root.path(), &host, &[(version, dll)]), Change::None, "{version}");
            assert!(accepted(root.path(), &host).is_empty(), "{version} came back");
        }
        assert_eq!(offer(root.path(), &host, &[("0.1.4", LATER)]), Change::First);
        assert_eq!(accepted(root.path(), &host), ["0.1.4"]);
    }

    /// The versions a launch of this editor would load.
    fn loads(root: &Path, host: &str) -> Vec<String> {
        let (_, pin) = sign(&payload(host));
        offered(&root.join(CACHE), &pin, host).unwrap().into_iter().map(|(_, file)| file.version).collect()
    }

    #[test]
    fn each_editor_build_has_its_own_accepted_versions() {
        let root = tempfile::tempdir().unwrap();
        let (one, other) = ("4".repeat(64), "3".repeat(64));
        assert_eq!(offer(root.path(), &one, &[("0.1.3", SECOND)]), Change::First);
        // Another build, or the next release, is rightly offered a lower number.
        assert_eq!(offer(root.path(), &other, &[("0.1.2", DLL)]), Change::First);
        assert_eq!(loads(root.path(), &other), ["0.1.2"]);
        // What is withdrawn from one is not withdrawn from the other.
        offer(root.path(), &one, &[]);
        assert_eq!(offer(root.path(), &one, &[("0.1.3", SECOND)]), Change::None);
        assert!(loads(root.path(), &one).is_empty());
        offer(root.path(), &other, &[("0.1.3", SECOND)]);
        assert_eq!(loads(root.path(), &other), ["0.1.3"]);
        // And the first still remembers after the other has stored lists of its own.
        assert_eq!(offer(root.path(), &one, &[("0.1.3", SECOND)]), Change::None);
        assert!(loads(root.path(), &one).is_empty());
    }

    #[test]
    fn a_withdrawal_that_another_editor_stored_first_is_not_missed() {
        let root = tempfile::tempdir().unwrap();
        let (one, other) = ("4".repeat(64), "3".repeat(64));
        offer(root.path(), &one, &[("0.1.3", SECOND)]);
        // The other editor stores the newer list, without the entry of the first.
        offer(root.path(), &other, &[("0.1.2", DLL)]);
        assert!(accepted(root.path(), &one).is_empty());
        assert_eq!(offer(root.path(), &one, &[]), Change::None);
        // The older list is served again.
        assert_eq!(offer(root.path(), &one, &[("0.1.3", SECOND)]), Change::None);
        assert!(loads(root.path(), &one).is_empty(), "the withdrawn build came back");
        assert_eq!(offer(root.path(), &one, &[("0.1.4", LATER)]), Change::First);
        assert_eq!(loads(root.path(), &one), ["0.1.4"]);
    }

    #[test]
    fn a_stop_between_the_two_files_neither_loads_a_withdrawn_build_nor_loses_a_new_one() {
        let root = tempfile::tempdir().unwrap();
        let host = "4".repeat(64);
        let dir = root.path().join(CACHE);
        let (receipt, kept) = (dir.join("receipt.json"), dir.join(HIGHEST));
        offer(root.path(), &host, &[("0.1.2", DLL)]);
        let (before, older) = (fs::read(&receipt).unwrap(), fs::read(&kept).unwrap());

        // A newer build: the receipt is first, and the kept versions follow at the next check.
        offer(root.path(), &host, &[("0.1.3", SECOND)]);
        fs::write(&kept, older).unwrap();
        assert_eq!(loads(root.path(), &host), ["0.1.3"]);
        assert_eq!(offer(root.path(), &host, &[("0.1.3", SECOND)]), Change::None);
        assert!(fs::read_to_string(&kept).unwrap().contains("0.1.3"));
        // A receipt from before the kept version is not loaded.
        let now = fs::read(&receipt).unwrap();
        fs::write(&receipt, before).unwrap();
        assert!(loads(root.path(), &host).is_empty());

        // A withdrawal: the kept versions are first, and the receipt still names the build.
        fs::write(&receipt, &now).unwrap();
        offer(root.path(), &host, &[]);
        fs::write(&receipt, now).unwrap();
        assert!(loads(root.path(), &host).is_empty(), "the withdrawn build would load");
        assert_eq!(offer(root.path(), &host, &[]), Change::None);
        assert!(accepted(root.path(), &host).is_empty());
    }

    #[test]
    fn kept_versions_that_cannot_be_written_do_not_keep_a_withdrawn_build() {
        let root = tempfile::tempdir().unwrap();
        let host = "4".repeat(64);
        offer(root.path(), &host, &[("0.1.2", DLL)]);
        let kept = root.path().join(CACHE).join(HIGHEST);
        fs::remove_file(&kept).unwrap();
        fs::create_dir(&kept).unwrap();
        let check = |builds: &[(&str, &[u8])]| try_offer(root.path(), &host, builds);
        // A newer build arrives too: the receipt alone then guards against older lists.
        assert!(check(&[("0.1.3", SECOND)]).is_err(), "the failure is reported");
        assert_eq!(loads(root.path(), &host), ["0.1.3"]);
        assert_eq!(check(&[("0.1.2", DLL)]), Ok(Change::None));
        assert_eq!(loads(root.path(), &host), ["0.1.3"]);
        assert!(check(&[]).is_err(), "the failure is reported");
        assert!(loads(root.path(), &host).is_empty(), "the withdrawn build would load");
    }

    #[test]
    fn unreadable_kept_versions_leave_the_receipt_in_charge_and_are_copied_aside() {
        let root = tempfile::tempdir().unwrap();
        let host = "2".repeat(64);
        assert_eq!(offer(root.path(), &host, &[("0.1.3", SECOND)]), Change::First);
        let file = root.path().join(CACHE).join("accepted-versions.json");
        let damaged = br#"{"schemaVersion":1,"editors":{"2":{"first-extension":7}}}"#;
        fs::write(&file, damaged).unwrap();
        assert_eq!(offer(root.path(), &host, &[("0.1.2", DLL)]), Change::None);
        assert_eq!(accepted(root.path(), &host), ["0.1.3"]);
        assert_eq!(offer(root.path(), &host, &[("0.1.4", LATER)]), Change::Updated);
        assert_eq!(fs::read(le_core::userfile::unreadable_path(&file, damaged)).unwrap(), damaged);
        assert!(fs::read_to_string(&file).unwrap().contains("0.1.4"));
    }

    #[test]
    fn signed_entries_require_exact_host_platform_version_origin_and_one_build_per_extension() {
        let host = "c".repeat(64);
        let check = |data: &Value| {
            let (bytes, pin) = sign(data);
            releases(&bytes, &pin, &host)
        };
        let mut wrong = payload(&host);
        wrong["extensions"][0]["editor_version"] = json!(if crate::BUILD == "1.0.0" { "2.0.0" } else { "1.0.0" });
        assert!(check(&wrong).unwrap().is_empty());
        for (key, value) in [
            ("url", "https://example.invalid/file.dll"),
            ("target", "windows-aarch64"),
            ("version", "1.0.0+dev"),
            ("id", "Not An Id"),
            ("id", ""),
        ] {
            let mut wrong = payload(&host);
            wrong["extensions"][0][key] = json!(value);
            assert!(check(&wrong).is_err(), "{key}");
        }
        let mut doubled = payload(&host);
        let second = doubled["extensions"][0].clone();
        doubled["extensions"].as_array_mut().unwrap().push(second);
        assert!(check(&doubled).is_err());
        let mut old_format = payload(&host);
        old_format["schema"] = json!(1);
        assert!(check(&old_format).is_err());
    }
}
