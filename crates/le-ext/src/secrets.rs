//! Where a plugin's secret settings and its sign-in session are kept: the
//! operating system's credential store (Windows Credential Manager, the macOS
//! Keychain, the Linux Secret Service), under names that include the plugin id.
//! Never a plain file.
//!
//! The `keyring` backend sits behind [`SecretStore`] so tests use
//! [`MemorySecretStore`] and never write the real credential store.
//!
//! The Windows credential store holds about 1,250 characters per entry, and a
//! session may be 16 KiB, so a long value is split over several entries
//! ([`Chunked`]) and put back together on reading.

use std::collections::BTreeMap;
use std::sync::Mutex;

/// The name every entry of the credential store is filed under.
pub const SERVICE: &str = "LlandowEditor plugins";

/// A place for secrets. Keys are plain names (`plugin:<id>:session`).
pub trait SecretStore: Send + Sync {
    /// `Ok(None)` when there is nothing under the key.
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    /// Not an error when there is nothing to delete.
    fn delete(&self, key: &str) -> Result<(), String>;
}

/// The key of one secret setting of a plugin.
pub fn setting_key(plugin_id: &str, setting_id: &str) -> String {
    format!("plugin:{plugin_id}:setting:{setting_id}")
}

/// The key of a plugin's sign-in session.
pub fn session_key(plugin_id: &str) -> String {
    format!("plugin:{plugin_id}:session")
}

/// One entry per key, with a limit on how long a value can be.
pub trait Raw: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
    /// The most characters one entry holds.
    fn limit(&self) -> usize;
}

/// The marker that starts the header of a value kept in pieces. The header is
/// the marker and the number of pieces, with `b` after it when they are the
/// second set (`key#b0`, …) rather than the first (`key#0`, …). A new value is
/// written into the set the header does not name, so the old one stays whole
/// until the header is switched.
const HEADER: &str = "\u{1}chunks:";

/// A [`SecretStore`] over entries of limited length: a longer value is kept as
/// numbered pieces with a header under `key`.
pub struct Chunked<R: Raw> {
    raw: R,
}

impl<R: Raw> Chunked<R> {
    pub fn over(raw: R) -> Self {
        Chunked { raw }
    }

    /// Which set of pieces the header under `key` names, if it names one.
    fn current_set(&self, key: &str) -> Result<Option<bool>, String> {
        Ok(self.raw.get(key)?.and_then(|v| v.strip_prefix(HEADER).map(|n| n.ends_with('b'))))
    }

    fn piece_key(key: &str, second: bool, i: usize) -> String {
        format!("{key}#{}{i}", if second { "b" } else { "" })
    }

    /// Delete the pieces of one set from number `from` on, whoever left them
    /// there. The last goes first, so that a failure leaves no gap that would
    /// hide the rest from the next call.
    fn clear(&self, key: &str, second: bool, from: usize) -> Result<(), String> {
        let mut end = from;
        while end < 1024 && self.raw.get(&Self::piece_key(key, second, end))?.is_some() {
            end += 1;
        }
        for i in (from..end).rev() {
            self.raw.delete(&Self::piece_key(key, second, i))?;
        }
        Ok(())
    }

    /// Write `value` as pieces of one set and then the header that names them.
    fn write_pieces(&self, key: &str, second: bool, value: &str, limit: usize) -> Result<usize, String> {
        let chars: Vec<char> = value.chars().collect();
        let mut n = 0;
        for piece in chars.chunks(limit) {
            self.raw.set(&Self::piece_key(key, second, n), &piece.iter().collect::<String>())?;
            n += 1;
        }
        self.raw.set(key, &format!("{HEADER}{n}{}", if second { "b" } else { "" }))?;
        Ok(n)
    }
}

impl<R: Raw> SecretStore for Chunked<R> {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        let Some(head) = self.raw.get(key)? else { return Ok(None) };
        let Some(n) = head.strip_prefix(HEADER) else { return Ok(Some(head)) };
        let (n, second) = n.strip_suffix('b').map_or((n, false), |n| (n, true));
        let n: usize = n.parse().map_err(|_| "a stored value is damaged".to_string())?;
        let mut out = String::new();
        for i in 0..n.min(1024) {
            match self.raw.get(&Self::piece_key(key, second, i))? {
                Some(p) => out.push_str(&p),
                None => return Err("a stored value is damaged (a piece is missing)".into()),
            }
        }
        Ok(Some(out))
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let old = self.current_set(key)?;
        let limit = self.raw.limit().saturating_sub(HEADER.len() + 8).max(16);
        // Which set holds the new value, and how many pieces of it.
        let (second, n) = if value.chars().count() <= limit && !value.starts_with(HEADER) {
            self.raw.set(key, value)?;
            (false, 0)
        } else {
            let second = old == Some(false);
            match self.write_pieces(key, second, value, limit) {
                Ok(n) => (second, n),
                Err(e) => {
                    // The old value is untouched; take back what was written.
                    let _ = self.clear(key, second, 0);
                    return Err(e);
                }
            }
        };
        // The new value is stored whatever happens now, so a piece that cannot
        // be deleted is left for the next call rather than reported.
        let _ = self.clear(key, second, n);
        let _ = self.clear(key, !second, 0);
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        // The header first, so that a reader never finds half a value.
        self.raw.delete(key)?;
        self.clear(key, false, 0)?;
        self.clear(key, true, 0)
    }
}

/// Where this system keeps credentials, as the user knows it.
#[cfg(windows)]
const STORE_NAME: &str = "Windows Credential Manager";
#[cfg(target_os = "macos")]
const STORE_NAME: &str = "the macOS Keychain";
#[cfg(all(unix, not(target_os = "macos")))]
const STORE_NAME: &str = "the Secret Service (GNOME Keyring or KWallet)";

/// The operating system's credential store.
pub struct OsRaw {
    service: String,
}

impl OsRaw {
    fn entry(&self, key: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(&self.service, key).map_err(|e| explain(&e))
    }
}

fn explain(e: &keyring::Error) -> String {
    match e {
        keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_) => {
            format!("the credential store ({STORE_NAME}) could not be reached: {e}")
        }
        _ => format!("the credential store ({STORE_NAME}) refused: {e}"),
    }
}

impl Raw for OsRaw {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        match self.entry(key)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(explain(&e)),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.entry(key)?.set_password(value).map_err(|e| explain(&e))
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(explain(&e)),
        }
    }

    fn limit(&self) -> usize {
        // Windows: 2,560 bytes as UTF-16, so about 1,280 characters; leave room.
        1000
    }
}

/// The operating system's credential store, for plugin settings and sessions.
pub type OsSecretStore = Chunked<OsRaw>;

impl OsSecretStore {
    /// The store the editor uses. Only the app should make this; tests use [`MemorySecretStore`].
    pub fn system() -> OsSecretStore {
        Chunked::over(OsRaw { service: SERVICE.to_string() })
    }
}

/// Entries in memory, for tests.
#[derive(Default)]
pub struct MemoryRaw {
    entries: Mutex<BTreeMap<String, String>>,
    limit: usize,
}

impl Raw for MemoryRaw {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.entries.lock().unwrap_or_else(|e| e.into_inner()).get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        if value.chars().count() > self.limit {
            return Err(format!("this store holds at most {} characters in one entry", self.limit));
        }
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
        Ok(())
    }

    fn limit(&self) -> usize {
        self.limit
    }
}

pub type MemorySecretStore = Chunked<MemoryRaw>;

impl MemorySecretStore {
    /// An in-memory store with no limit worth speaking of.
    pub fn new() -> MemorySecretStore {
        Chunked::over(MemoryRaw { entries: Mutex::default(), limit: usize::MAX / 4 })
    }

    /// An in-memory store whose entries hold at most `limit` characters, to test splitting.
    pub fn with_limit(limit: usize) -> MemorySecretStore {
        Chunked::over(MemoryRaw { entries: Mutex::default(), limit })
    }

    /// The names of the entries (not the values), for tests.
    pub fn keys(&self) -> Vec<String> {
        self.raw.entries.lock().unwrap_or_else(|e| e.into_inner()).keys().cloned().collect()
    }
}

impl Default for MemorySecretStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_round_trips_and_deletes() {
        let s = MemorySecretStore::new();
        assert_eq!(s.get("k").unwrap(), None);
        s.set("k", "v1").unwrap();
        s.set("k", "v2").unwrap();
        assert_eq!(s.get("k").unwrap().as_deref(), Some("v2"));
        s.delete("k").unwrap();
        s.delete("k").unwrap();
        assert_eq!(s.get("k").unwrap(), None);
    }

    #[test]
    fn a_long_value_is_split_over_entries_and_put_back_together() {
        let s = MemorySecretStore::with_limit(64);
        let long: String = (0..5000).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
        s.set("k", &long).unwrap();
        assert!(s.keys().len() > 10, "{:?}", s.keys().len());
        assert_eq!(s.get("k").unwrap().as_deref(), Some(long.as_str()));
        // A shorter value leaves no stale pieces behind.
        s.set("k", "short").unwrap();
        assert_eq!(s.keys(), vec!["k".to_string()]);
        assert_eq!(s.get("k").unwrap().as_deref(), Some("short"));
        // A long one again, then deleted: nothing is left.
        s.set("k", &long).unwrap();
        s.set("k", &long[..300]).unwrap();
        assert_eq!(s.get("k").unwrap().as_deref(), Some(&long[..300]));
        s.delete("k").unwrap();
        assert!(s.keys().is_empty());
        // Non-ASCII text survives the split.
        let odd = "naïve ☂ ".repeat(40);
        s.set("u", &odd).unwrap();
        assert_eq!(s.get("u").unwrap().as_deref(), Some(odd.as_str()));
    }

    #[test]
    fn a_value_that_looks_like_a_header_is_stored_as_pieces_not_misread() {
        let s = MemorySecretStore::new();
        let tricky = format!("{HEADER}3");
        s.set("k", &tricky).unwrap();
        assert_eq!(s.get("k").unwrap().as_deref(), Some(tricky.as_str()));
    }

    /// Fails every write of an entry whose name ends in `failing`.
    struct FailingRaw {
        inner: MemoryRaw,
        failing: Mutex<Option<&'static str>>,
    }

    impl Raw for FailingRaw {
        fn get(&self, key: &str) -> Result<Option<String>, String> {
            self.inner.get(key)
        }

        fn set(&self, key: &str, value: &str) -> Result<(), String> {
            if self.failing.lock().unwrap().is_some_and(|end| key.ends_with(end)) {
                return Err("the store refused".into());
            }
            self.inner.set(key, value)
        }

        fn delete(&self, key: &str) -> Result<(), String> {
            self.inner.delete(key)
        }

        fn limit(&self) -> usize {
            self.inner.limit()
        }
    }

    #[test]
    fn a_write_that_fails_part_way_leaves_the_old_value_whole() {
        let raw = FailingRaw { inner: MemoryRaw { entries: Mutex::default(), limit: 64 }, failing: Mutex::default() };
        let s = Chunked::over(raw);
        let (old, new) = ("a".repeat(300), "b".repeat(300));
        // Written twice, so that both sets of piece names have been in use.
        for value in [&old, &new, &old] {
            s.set("k", value).unwrap();
            assert_eq!(s.get("k").unwrap().as_ref(), Some(value));
        }
        let names = s.raw.inner.entries.lock().unwrap().keys().cloned().collect::<Vec<_>>();
        // The second piece under either naming, then the header.
        for failing in ["1", "k"] {
            *s.raw.failing.lock().unwrap() = Some(failing);
            assert!(s.set("k", &new).is_err(), "{failing}");
            assert_eq!(s.get("k").unwrap().as_ref(), Some(&old), "{failing}");
            assert_eq!(s.raw.inner.entries.lock().unwrap().keys().cloned().collect::<Vec<_>>(), names, "nothing of the new one stays");
        }
        *s.raw.failing.lock().unwrap() = None;
        s.set("k", &new).unwrap();
        assert_eq!(s.get("k").unwrap().as_ref(), Some(&new));
        s.delete("k").unwrap();
        assert!(s.raw.inner.entries.lock().unwrap().is_empty());
    }

    #[test]
    fn a_value_stored_in_numbered_pieces_still_loads_and_is_replaced_cleanly() {
        let s = MemorySecretStore::with_limit(64);
        s.raw.set("k#0", "old ").unwrap();
        s.raw.set("k#1", "value").unwrap();
        s.raw.set("k", &format!("{HEADER}2")).unwrap();
        assert_eq!(s.get("k").unwrap().as_deref(), Some("old value"));
        s.set("k", "short").unwrap();
        assert_eq!(s.keys(), vec!["k".to_string()]);
    }

    #[test]
    fn the_names_include_the_plugin_id() {
        assert_eq!(setting_key("acme.tool", "token"), "plugin:acme.tool:setting:token");
        assert_eq!(session_key("acme.tool"), "plugin:acme.tool:session");
    }
}
