//! The proxy Windows is set to use: "Use a proxy server" in Settings > Network
//! & internet > Proxy (Internet Options), read from this user's registry. Only
//! the proxy server and its exceptions can be read. A setup script and
//! automatic detection need the system's own script engine and are named, not
//! followed.

use super::{Plan, Route};

/// The Windows proxy setting of this user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Internet {
    /// "Use a proxy server" is on.
    pub enabled: bool,
    /// `host:port`, or a list such as `http=a:80;https=b:8080`.
    pub server: String,
    /// The exceptions, separated by `;`. `<local>` is every name without a dot.
    pub bypass: String,
    /// A setup script is set.
    pub script: bool,
}

/// `text` against a pattern in which `*` stands for any run of characters.
fn matches(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else { return false };
    let mut parts = parts.peekable();
    if parts.peek().is_none() {
        return rest.is_empty();
    }
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    true
}

impl Internet {
    fn excepted(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        self.bypass.split(';').map(|entry| entry.trim().to_ascii_lowercase()).filter(|entry| !entry.is_empty()).any(|entry| {
            if entry == "<local>" {
                return !host.contains('.');
            }
            let entry = entry.split_once("://").map_or(entry.as_str(), |(_, rest)| rest);
            matches(entry, &host)
        })
    }

    /// The entry for HTTPS requests: the one server for everything, or the `https=` one of a list.
    fn server_for_https(&self) -> Option<&str> {
        let server = self.server.trim();
        if !server.contains('=') {
            return Some(server).filter(|s| !s.is_empty());
        }
        server.split(';').find_map(|entry| entry.trim().strip_prefix("https=")).filter(|s| !s.is_empty())
    }

    pub(super) fn plan(&self, host: &str) -> Plan {
        const SCRIPT: &str = "Windows is set to use a proxy setup script, which the editor cannot read, so no proxy is used. Choose This proxy and enter the address.";
        if !self.enabled || self.server.trim().is_empty() {
            let why = if self.script { SCRIPT } else { "Windows names no proxy server, so none is used." };
            return Plan::new(Route::Direct, why);
        }
        if self.excepted(host) {
            return Plan::new(Route::Direct, format!("The Windows proxy setting excepts {host}, so no proxy is used."));
        }
        let Some(server) = self.server_for_https() else {
            return Plan::new(Route::Direct, "The Windows proxy setting names no proxy for HTTPS, so none is used.");
        };
        match super::read(server) {
            Ok((address, _)) => Plan::new(Route::Via(address), "The proxy server in the Windows proxy setting is used."),
            Err(why) => Plan::new(
                Route::Direct,
                format!("The proxy server in the Windows proxy setting cannot be used, so no proxy is used. {why}"),
            ),
        }
    }
}

/// This user's setting. `None` where there is none to read.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn internet() -> Option<Internet> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::PCWSTR;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    let text = |name: &str| -> String {
        let name = wide(name);
        // Far longer than a real proxy list. A longer value reads as empty.
        let mut buffer = vec![0u16; 4096];
        let mut bytes = (buffer.len() * 2) as u32;
        // SAFETY: the names end in a zero, and `bytes` is the size of `buffer`, which outlives the call.
        let read = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if read.is_err() {
            return String::new();
        }
        let filled = (bytes as usize / 2).min(buffer.len());
        let end = buffer[..filled].iter().position(|c| *c == 0).unwrap_or(filled);
        String::from_utf16_lossy(&buffer[..end])
    };
    let name = wide("ProxyEnable");
    let (mut enabled, mut bytes) = (0u32, 4u32);
    // SAFETY: as above; the value is asked for as a 32-bit number and `enabled` is one.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::from_mut(&mut enabled).cast()),
            Some(&mut bytes),
        )
    };
    Some(Internet {
        enabled: read.is_ok() && enabled != 0,
        server: text("ProxyServer"),
        bypass: text("ProxyOverride"),
        script: !text("AutoConfigURL").trim().is_empty(),
    })
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
pub(super) fn internet() -> Option<Internet> {
    None
}
