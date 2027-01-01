//! What a provider may be told about this installation and this computer, when
//! the user has allowed it: the install serial number and a machine identifier.
//!
//! **The serial number** is made once, at the first start, from 80 random bits
//! given by the operating system's random source. It is not derived from the
//! computer and the open editor sends it nowhere; it exists so that a provider
//! the user allows (capability `install.serial`, or an accepted native
//! extension) can tell installations apart. It is kept in the per-user file
//! `installation.json`.
//!
//! Format: `LE-` and four groups of five characters, `LE-XXXXX-XXXXX-XXXXX-XXXXX`,
//! in Crockford's base32 (`0-9 A-Z` without `I`, `L`, `O`, `U`). The twenty
//! characters are sixteen for the 80 random bits (five bits each) followed by
//! four check characters: the first 20 bits of
//! `SHA-256("llandoweditor-serial-v1" 0x00 <the ten bytes>)`. A serial that
//! fails its check is not read back. Reading is forgiving in the way Crockford
//! intends: lower case, `O` as `0`, `I` and `L` as `1`, and the hyphens
//! optional.
//!
//! **The machine identifier** starts from a secret the operating system keeps
//! for this computer (Windows: `MachineGuid` under
//! `HKLM\SOFTWARE\Microsoft\Cryptography`; Linux: `/etc/machine-id`; macOS: the
//! `IOPlatformUUID`). That secret is never given out. A provider gets
//! `sha256("llandoweditor-machine-ident-v1" 0x00 <provider id> 0x00 <secret>)`
//! as lower-case hex, so two providers cannot compare their values and learn
//! that they are on the same computer.
//!
//! Windows is read with `reg.exe query` (read-only) and macOS with `ioreg`
//! rather than a new crate: the open build gains no dependency for this, the
//! value is read once per run, and a failure of any kind is simply "no
//! identifier".

use std::fmt;
use std::path::Path;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The format number of the per-user `installation.json`. Its own number: a
/// file of another version, or with none, is not read (a new serial is made
/// instead), and is copied aside once before this build overwrites it
/// (`le_core::userfile`).
pub const INSTALLATION_VERSION: u32 = 1;

/// Crockford's base32 alphabet.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// The file name in the per-user configuration folder.
pub const FILE_NAME: &str = "installation.json";

fn encode(bits: u128, chars: usize) -> String {
    (0..chars).rev().map(|i| ALPHABET[((bits >> (5 * i)) & 31) as usize] as char).collect()
}

fn decode_char(c: char) -> Option<u8> {
    let c = match c.to_ascii_uppercase() {
        'O' => '0',
        'I' | 'L' => '1',
        c => c,
    };
    ALPHABET.iter().position(|&a| a as char == c).map(|p| p as u8)
}

fn check_bits(data: &[u8; 10]) -> u128 {
    let mut h = Sha256::new();
    h.update(b"llandoweditor-serial-v1\0");
    h.update(data);
    let d = h.finalize();
    // The first 20 bits.
    ((d[0] as u128) << 12) | ((d[1] as u128) << 4) | ((d[2] as u128) >> 4)
}

/// A serial number from ten bytes.
pub fn serial_from_bytes(data: &[u8; 10]) -> String {
    let mut bits = 0u128;
    for b in data {
        bits = (bits << 8) | *b as u128;
    }
    let text = format!("{}{}", encode(bits, 16), encode(check_bits(data), 4));
    let groups: Vec<&str> = (0..4).map(|i| &text[i * 5..i * 5 + 5]).collect();
    format!("LE-{}", groups.join("-"))
}

/// A new serial number from the operating system's random source.
pub fn new_serial() -> String {
    use rand::TryRng;
    let mut data = [0u8; 10];
    rand::rngs::SysRng.try_fill_bytes(&mut data).expect("the operating system's random source failed");
    serial_from_bytes(&data)
}

/// The serial number in its one written form, or `None` when `text` is not a
/// serial number with a correct check.
pub fn parse_serial(text: &str) -> Option<String> {
    let t = text.trim();
    let body = t.strip_prefix("LE-").or_else(|| t.strip_prefix("le-"))?;
    let digits: Vec<u8> = body.chars().filter(|c| *c != '-').map(decode_char).collect::<Option<_>>()?;
    if digits.len() != 20 || body.chars().filter(|c| *c == '-').count() > 4 {
        return None;
    }
    let value = |range: std::ops::Range<usize>| digits[range].iter().fold(0u128, |a, d| (a << 5) | *d as u128);
    let bits = value(0..16);
    let mut data = [0u8; 10];
    for (i, b) in data.iter_mut().enumerate() {
        *b = (bits >> (8 * (9 - i))) as u8;
    }
    (value(16..20) == check_bits(&data)).then(|| serial_from_bytes(&data))
}

/// `installation.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallationFile {
    pub serial: String,
    /// When it was made, seconds since 1970.
    #[serde(default)]
    pub created_unix: u64,
    /// Set when the serial is new because the saved one could not be used or saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regenerated: Option<Regenerated>,
}

/// The note kept when the serial was made again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Regenerated {
    pub at_unix: u64,
    pub reason: String,
}

fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Read the installation file, or make (and save) a new serial. Returns the
/// file as it now is. A file that is missing at the very first start is simply
/// created; one that is damaged, has no valid serial or is of another format
/// is copied aside and replaced, and says so in `regenerated`. A file that
/// cannot be read is left alone, and the new serial is for this run only. If
/// the file cannot be written the serial still works for this run, and
/// `regenerated` says that too.
pub fn load_or_create(path: &Path) -> InstallationFile {
    let existing = le_core::project::fsio::read_bounded(path, le_core::limits::MAX_SMALL_FILE_BYTES);
    let (mut reason, replace) = match existing {
        Ok(bytes) => {
            if le_core::userfile::newer_than(&bytes, INSTALLATION_VERSION).is_some() {
                ("the file was written by a newer LlandowEditor and could not be read".to_string(), true)
            } else if le_core::userfile::older_than(&bytes, INSTALLATION_VERSION) {
                ("the file was written by an older LlandowEditor and is no longer read".to_string(), true)
            } else {
                match parse_file(&bytes) {
                    Some(file) => return file,
                    None => ("the file was damaged or its serial number did not pass its check".to_string(), true),
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), true),
        // It may well hold a good serial: keep it for a start that can read it.
        Err(e) => (format!("the file could not be read ({e})"), false),
    };
    let at = now_unix();
    let note = |reason: &str| (!reason.is_empty()).then(|| Regenerated { at_unix: at, reason: reason.to_string() });
    let mut file = InstallationFile { serial: new_serial(), created_unix: at, regenerated: note(&reason) };
    if replace && let Err(e) = save(path, &file) {
        if !reason.is_empty() {
            reason.push_str("; ");
        }
        reason.push_str(&format!("the new one could not be saved: {e}"));
        file.regenerated = note(&reason);
    }
    file
}

/// The installation file in `bytes`, if its serial number passes its check.
fn parse_file(bytes: &[u8]) -> Option<InstallationFile> {
    let file = serde_json::from_slice::<InstallationFile>(bytes).ok()?;
    parse_serial(&file.serial).map(|serial| InstallationFile { serial, ..file })
}

fn save(path: &Path, file: &InstallationFile) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    le_core::userfile::before_overwrite_checked(path, INSTALLATION_VERSION, |b| {
        !le_core::userfile::older_than(b, INSTALLATION_VERSION) && parse_file(b).is_some()
    })?;
    let value = le_core::userfile::stamped(serde_json::to_value(file).expect("installation serialises"), INSTALLATION_VERSION);
    le_core::project::fsio::atomic_write(path, &serde_json::to_vec_pretty(&value).expect("installation serialises"))
}

/// The computer's own secret. Never shown, never given out: its `Debug` says nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct MachineSecret(String);

impl fmt::Debug for MachineSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MachineSecret(..)")
    }
}

impl MachineSecret {
    /// A secret from a value read from the system (checked: not empty, not
    /// absurdly long, not all zeros).
    pub fn new(text: &str) -> Option<MachineSecret> {
        let t = text.trim();
        let useful = !t.is_empty() && t.len() <= 200 && t.chars().any(|c| c.is_ascii_alphanumeric() && c != '0');
        useful.then(|| MachineSecret(t.to_string()))
    }

    /// The identifier this provider gets: lower-case hex of
    /// `sha256("llandoweditor-machine-ident-v1" 0x00 provider_id 0x00 secret)`.
    pub fn ident_for(&self, provider_id: &str) -> String {
        let mut h = Sha256::new();
        h.update(b"llandoweditor-machine-ident-v1\0");
        h.update(provider_id.as_bytes());
        h.update([0]);
        h.update(self.0.as_bytes());
        le_core::project::fsio::hex(&h.finalize())
    }
}

/// `MachineGuid` out of the text `reg query HKLM\SOFTWARE\Microsoft\Cryptography /v MachineGuid` prints.
pub fn parse_reg_output(out: &str) -> Option<String> {
    out.lines().find_map(|l| {
        let mut parts = l.split_whitespace();
        (parts.next()? == "MachineGuid" && parts.next()? == "REG_SZ").then(|| parts.next().map(str::to_string)).flatten()
    })
}

/// `IOPlatformUUID` out of the text `ioreg -rd1 -c IOPlatformExpertDevice` prints.
pub fn parse_ioreg_output(out: &str) -> Option<String> {
    out.lines().find(|l| l.contains("IOPlatformUUID")).and_then(|l| l.split('"').nth(3)).map(str::to_string)
}

/// Read the machine secret from the operating system. `None` on any failure
/// and on systems this does not know.
pub fn read_machine_secret() -> Option<MachineSecret> {
    let text = platform_secret()?;
    MachineSecret::new(&text)
}

#[cfg(windows)]
fn platform_secret() -> Option<String> {
    use std::os::windows::process::CommandExt;
    // reg.exe by its full path, so nothing on PATH can stand in for it; no console window.
    let root = std::env::var_os("SystemRoot").filter(|v| !v.is_empty())?;
    let reg = std::path::Path::new(&root).join("System32").join("reg.exe");
    let out = std::process::Command::new(reg)
        .args(["query", r"HKLM\SOFTWARE\Microsoft\Cryptography", "/v", "MachineGuid"])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    out.status.success().then(|| parse_reg_output(&String::from_utf8_lossy(&out.stdout))).flatten()
}

#[cfg(target_os = "macos")]
fn platform_secret() -> Option<String> {
    let out = std::process::Command::new("/usr/sbin/ioreg").args(["-rd1", "-c", "IOPlatformExpertDevice"]).output().ok()?;
    out.status.success().then(|| parse_ioreg_output(&String::from_utf8_lossy(&out.stdout))).flatten()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_secret() -> Option<String> {
    ["/etc/machine-id", "/var/lib/dbus/machine-id"]
        .iter()
        .find_map(|p| le_core::project::fsio::read_bounded(Path::new(p), 4096).ok().and_then(|b| String::from_utf8(b).ok()))
}

#[cfg(not(any(windows, unix)))]
fn platform_secret() -> Option<String> {
    None
}

/// What a provider can be told about this installation. Cheap to share; the
/// machine secret is read from the system the first time it is asked for.
pub struct Identity {
    serial: Option<String>,
    /// Said under the serial number when it had to be made again.
    note: Option<String>,
    machine: Source,
}

enum Source {
    System(OnceLock<Option<MachineSecret>>),
    Fixed(Option<MachineSecret>),
}

impl Identity {
    /// This installation: the serial from `installation.json` in `config_dir`
    /// (made if it is missing; `None` without a folder) and the system's machine secret.
    pub fn system(config_dir: Option<&Path>) -> Identity {
        let file = config_dir.map(|d| load_or_create(&d.join(FILE_NAME)));
        let note = file
            .as_ref()
            .and_then(|f| f.regenerated.as_ref())
            .map(|r| format!("This is a new serial number: the saved one could not be used ({}).", r.reason));
        Identity { serial: file.map(|f| f.serial), note, machine: Source::System(OnceLock::new()) }
    }

    /// Fixed values, for tests and tools.
    pub fn fixed(serial: Option<&str>, machine_secret: Option<&str>) -> Identity {
        Identity { serial: serial.map(str::to_string), note: None, machine: Source::Fixed(machine_secret.and_then(MachineSecret::new)) }
    }

    /// Nothing known.
    pub fn none() -> Identity {
        Identity::fixed(None, None)
    }

    pub fn serial(&self) -> Option<&str> {
        self.serial.as_deref()
    }

    /// Why the serial number is a new one, when it had to be made again.
    pub fn serial_note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    pub fn machine_secret(&self) -> Option<MachineSecret> {
        match &self.machine {
            Source::System(cell) => cell.get_or_init(read_machine_secret).clone(),
            Source::Fixed(m) => m.clone(),
        }
    }

    /// The identifier for one provider (see the module notes).
    pub fn machine_ident(&self, provider_id: &str) -> Option<String> {
        self.machine_secret().map(|m| m.ident_for(provider_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("le-install-{}-{}", std::process::id(), le_core::maps::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_serial_has_the_documented_shape_and_round_trips() {
        let s = serial_from_bytes(&[0xAB; 10]);
        assert!(s.starts_with("LE-") && s.len() == 3 + 20 + 3, "{s}");
        let groups: Vec<&str> = s[3..].split('-').collect();
        assert_eq!(groups.len(), 4);
        assert!(groups.iter().all(|g| g.len() == 5 && g.bytes().all(|b| ALPHABET.contains(&b))), "{s}");
        assert_eq!(parse_serial(&s).as_deref(), Some(s.as_str()));
        // Forgiving of case, I/L/O and missing hyphens.
        assert_eq!(parse_serial(&s.to_lowercase()).as_deref(), Some(s.as_str()));
        assert_eq!(parse_serial(&s.replace('-', "").replacen("LE", "LE-", 1)).as_deref(), Some(s.as_str()));
        // Two different random serials differ, and each is valid.
        let (a, b) = (new_serial(), new_serial());
        assert_ne!(a, b);
        assert!(parse_serial(&a).is_some() && parse_serial(&b).is_some());
    }

    #[test]
    fn the_80_bits_are_the_ten_bytes_and_a_wrong_character_fails_its_check() {
        let data = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
        let s = serial_from_bytes(&data);
        let body: String = s[3..].chars().filter(|c| *c != '-').collect();
        // 16 characters carry 80 bits: decoding them gives the bytes back.
        let bits = body[..16].chars().fold(0u128, |a, c| (a << 5) | decode_char(c).unwrap() as u128);
        assert_eq!(bits, (0..10).fold(0u128, |a, i| (a << 8) | data[i] as u128));
        // Changing any one character is caught.
        for i in 0..20 {
            let mut chars: Vec<char> = body.chars().collect();
            chars[i] = if chars[i] == '2' { '3' } else { '2' };
            let text: String = chars.iter().collect();
            let bad = format!("LE-{}-{}-{}-{}", &text[0..5], &text[5..10], &text[10..15], &text[15..20]);
            assert_eq!(parse_serial(&bad), None, "{bad}");
        }
        for bad in
            ["", "LE-", "XX-AAAAA-AAAAA-AAAAA-AAAAA", "LE-AAAAA-AAAAA-AAAAA", "LE-UUUUU-AAAAA-AAAAA-AAAAA", "LE-AAAAA-AAAAA-AAAAA-AAAAA-A"]
        {
            assert_eq!(parse_serial(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_file_is_made_once_kept_and_carries_its_version() {
        let dir = temp();
        let file = dir.join(FILE_NAME);
        let first = load_or_create(&file);
        assert!(parse_serial(&first.serial).is_some() && first.regenerated.is_none());
        let again = load_or_create(&file);
        assert_eq!(again, first, "the same serial every time");
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(json["schemaVersion"], INSTALLATION_VERSION);
        assert_eq!(json["serial"], first.serial);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_newer_or_older_file_gets_a_new_serial_and_a_note() {
        let dir = temp();
        let file = dir.join(FILE_NAME);
        let first = load_or_create(&file);
        for (junk, why) in [
            (b"not json".to_vec(), "damaged"),
            (br#"{"schemaVersion":1,"serial":"LE-AAAAA-AAAAA-AAAAA-AAAAA"}"#.to_vec(), "check"),
            (br#"{"schemaVersion":9,"serial":"x"}"#.to_vec(), "newer"),
            (format!(r#"{{"serial":"{}"}}"#, first.serial).into_bytes(), "older"),
        ] {
            std::fs::write(&file, &junk).unwrap();
            let made = load_or_create(&file);
            assert_ne!(made.serial, first.serial);
            assert!(parse_serial(&made.serial).is_some());
            let note = made.regenerated.as_ref().expect("a note is kept");
            assert!(note.reason.contains(why), "{}", note.reason);
            // And it is what the file now holds.
            assert_eq!(load_or_create(&file), made);
        }
        // The newer file was copied aside once.
        assert!(dir.join("installation.json.newer-9.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_with_a_field_of_the_wrong_kind_is_kept_before_it_is_overwritten() {
        let dir = temp();
        let file = dir.join(FILE_NAME);
        let wrong = br#"{"schemaVersion":1,"serial":5}"#;
        std::fs::write(&file, wrong).unwrap();
        let made = load_or_create(&file);
        assert!(parse_serial(&made.serial).is_some());
        assert_eq!(std::fs::read(le_core::userfile::unreadable_path(&file, wrong)).unwrap(), wrong);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_alone() {
        let dir = temp();
        let file = dir.join(FILE_NAME);
        // Larger than the reader accepts, so it fails with something other than "not found".
        let mut large = format!(r#"{{"schemaVersion":1,"serial":"{}"}}"#, new_serial()).into_bytes();
        large.resize(le_core::limits::MAX_SMALL_FILE_BYTES as usize + 1, b' ');
        std::fs::write(&file, &large).unwrap();
        let made = load_or_create(&file);
        assert!(std::fs::read(&file).unwrap() == large, "not replaced");
        assert!(made.regenerated.unwrap().reason.contains("could not be read"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_serial_that_cannot_be_saved_says_so() {
        let dir = temp();
        // A file where the folder should be.
        std::fs::write(dir.join("blocked"), b"x").unwrap();
        let made = load_or_create(&dir.join("blocked").join(FILE_NAME));
        assert!(parse_serial(&made.serial).is_some());
        let note = made.regenerated.expect("a note is kept");
        // Windows says the file is not there and fails at saving; elsewhere reading already fails.
        assert!(note.reason.contains("could not be saved") || note.reason.contains("could not be read"), "{}", note.reason);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_machine_identifier_differs_per_provider_and_never_shows_the_secret() {
        let secret = MachineSecret::new("  1234-ABCD-5678  ").unwrap();
        let (a, b) = (secret.ident_for("plugin-a"), secret.ident_for("plugin-b"));
        assert_ne!(a, b);
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)));
        assert!(!a.contains("1234") && !format!("{secret:?}").contains("1234"));
        // Exactly the documented derivation.
        let mut h = Sha256::new();
        h.update(b"llandoweditor-machine-ident-v1\0plugin-a\x001234-ABCD-5678");
        assert_eq!(a, h.finalize().iter().map(|x| format!("{x:02x}")).collect::<String>());
        // A different computer gives a different value.
        assert_ne!(MachineSecret::new("other").unwrap().ident_for("plugin-a"), a);
        for useless in ["", "   ", "0000-0000", &"x".repeat(201)] {
            assert!(MachineSecret::new(useless).is_none(), "{useless:?}");
        }
    }

    #[test]
    fn the_system_outputs_are_read_leniently() {
        let reg = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Cryptography\r\n    MachineGuid    REG_SZ    6f1b2c3d-0000-4abc-8def-0123456789ab\r\n\r\n";
        assert_eq!(parse_reg_output(reg).as_deref(), Some("6f1b2c3d-0000-4abc-8def-0123456789ab"));
        assert_eq!(parse_reg_output("ERROR: The system was unable to find the specified registry key or value."), None);
        let ioreg = "  | {\n  |   \"IOPlatformSerialNumber\" = \"C02X\"\n  |   \"IOPlatformUUID\" = \"11111111-2222-3333-4444-555555555555\"\n  | }";
        assert_eq!(parse_ioreg_output(ioreg).as_deref(), Some("11111111-2222-3333-4444-555555555555"));
        assert_eq!(parse_ioreg_output("nothing"), None);
    }

    #[test]
    fn identity_gives_what_it_was_given() {
        let id = Identity::fixed(Some("LE-X"), Some("secret"));
        assert_eq!(id.serial(), Some("LE-X"));
        assert_eq!(id.machine_ident("p").unwrap(), MachineSecret::new("secret").unwrap().ident_for("p"));
        assert_ne!(id.machine_ident("p"), id.machine_ident("q"));
        let none = Identity::none();
        assert!((none.serial().is_none(), none.machine_ident("p").is_none()) == (true, true));
    }
}
