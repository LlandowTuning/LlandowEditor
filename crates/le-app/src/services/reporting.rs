//! Optional public reports. No account, installation key, project or plugin is needed.
//! The existing identity provider derives different machine identifiers for each
//! purpose. OS identifiers and the local serial never appear on the wire.
use le_services::feedback::{Delivery, Kind, Report};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;
use uuid::Uuid;

#[cfg(not(feature = "dev-tools"))]
const API: &str = "https://tuning.wales/api/lteditor-desktop/v1/public/ops";
#[cfg(feature = "dev-tools")]
const API: &str = "https://dev.tuning.wales/api/lteditor-desktop/v1/public/ops";

fn scoped(machine: &le_ext::Identity, purpose: &str) -> Option<String> {
    machine.machine_ident(&format!("tuning.wales/llandoweditor/v1/{purpose}"))
}

pub fn fingerprint(crash: bool) -> Option<String> {
    #[cfg(test)]
    let machine = &le_ext::Identity::fixed(None, Some("report-test-machine"));
    #[cfg(not(test))]
    static MACHINE: OnceLock<le_ext::Identity> = OnceLock::new();
    #[cfg(not(test))]
    let machine = MACHINE.get_or_init(|| le_ext::Identity::system(None));
    scoped(machine, if crash { "crash" } else { "feedback" })
}

fn post(path: &str, id: &str, bytes: &[u8]) -> Option<(u16, Value)> {
    if bytes.len() > 65536 {
        return Some((413, Value::Null));
    }
    let host = API.split('/').nth(2).unwrap_or_default();
    let agent = crate::proxy::agent(ureq::AgentBuilder::new(), host).redirects(0).timeout(Duration::from_secs(10)).build();
    let response =
        match agent.post(&format!("{API}/{path}")).set("Idempotency-Key", id).set("Content-Type", "application/json").send_bytes(bytes) {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(_) => return None,
        };
    let status = response.status();
    let mut body = Vec::new();
    response.into_reader().take(8193).read_to_end(&mut body).ok()?;
    if body.len() > 8192 {
        return None;
    }
    Some((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

fn receipt(report: &Report, reply: Option<(u16, Value)>) -> Delivery {
    if let Some((status, body)) = reply {
        if matches!(status, 400 | 413 | 415 | 422) {
            return Delivery::Refused { code: format!("http_{status}") };
        }
        if (status == 201 || (status == 409 && body["code"] == "already_received"))
            && body["reportId"] == report.report_id
            && let Some(reference) = body["reference"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        {
            return Delivery::Filed { reference: Some(reference.to_string()) };
        }
    }
    Delivery::Later { detail: "Crash reporting is unavailable. The report stays on this computer for retry.".into() }
}

pub fn crash(report: &Report) -> Delivery {
    if report.kind != Kind::Crash || report.contact_ok || report.installation_fingerprint.is_none() {
        return Delivery::Later { detail: "Review the crash report before sending.".into() };
    }
    receipt(report, post("support.crash", &report.report_id, &report.to_json()))
}

fn event(id: Uuid, name: &str, fp: &str) -> Value {
    json!({ "eventId": id.to_string(), "event": name, "installationFingerprint": fp,
        "clientBuild": crate::BUILD, "os": std::env::consts::OS, "arch": std::env::consts::ARCH })
}

fn install_id(fp: &str, created: u128, build: &str) -> Uuid {
    let digest = Sha256::digest(format!("installation-v1\0{fp}\0{created}\0{build}").as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

fn report_run(fp: &str, created: Option<u128>, dir: Option<&std::path::Path>, mut send: impl FnMut(Uuid, &str) -> bool) {
    if let (Some(t), Some(dir)) = (created, dir) {
        let id = install_id(fp, t, crate::BUILD);
        let marker = dir.join("usage-installation.id");
        if std::fs::read_to_string(&marker).ok().as_deref() != Some(&id.to_string()) && send(id, "program_installed") {
            let _ = le_core::project::fsio::atomic_write(&marker, id.to_string().as_bytes());
        }
    }
    send(Uuid::new_v4(), "program_opened");
}

/// At most one open per process. Installation is measured on first opted-in use
/// of this executable. A retry keeps its ID even after a lost acknowledgement.
pub fn record_usage() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let _ = std::thread::Builder::new().name("usage-counts".into()).spawn(|| {
            let Some(fp) = scoped(&le_ext::Identity::system(None), "usage") else { return };
            let created = std::env::current_exe()
                .and_then(std::fs::metadata)
                .and_then(|m| m.created())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            report_run(&fp, created.map(|d| d.as_nanos()), crate::app::settings::config_dir().as_deref(), |id, name| {
                let text = id.to_string();
                let bytes = event(id, name, &fp).to_string();
                post("app.events", &text, bytes.as_bytes()).is_some_and(|(s, body)| matches!(s, 200 | 201) && body["eventId"] == text)
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reinstall_changes_event_id_but_keeps_a_scoped_machine() {
        let first = le_ext::Identity::fixed(Some("one"), Some("computer-42"));
        let second = le_ext::Identity::fixed(Some("two"), Some("computer-42"));
        let fp = scoped(&first, "usage").unwrap();
        assert_eq!(fp, scoped(&second, "usage").unwrap());
        assert_ne!(fp, scoped(&first, "crash").unwrap());
        assert_ne!(scoped(&first, "crash"), scoped(&first, "feedback"));
        assert!(scoped(&le_ext::Identity::none(), "usage").is_none());
        let id = install_id(&fp, 7, "1.0.0");
        assert_eq!(id, install_id(&fp, 7, "1.0.0"));
        assert_ne!(id, install_id(&fp, 8, "1.0.0"));
        let payload = event(id, "program_installed", &fp);
        assert_eq!(payload.as_object().unwrap().len(), 6);
        assert!(!payload.to_string().contains("computer-42"));
    }

    #[test]
    fn acknowledgements_suppress_only_installation_retries() {
        let dir = std::env::temp_dir().join(format!("le-usage-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let mut installs = vec![];
        let mut opens = std::collections::HashSet::new();
        for (created, ok) in [(Some(1), false), (Some(1), true), (Some(1), true), (Some(2), true), (None, true)] {
            report_run("stable-test-id", created, Some(&dir), |id, name| {
                match name {
                    "program_installed" => installs.push(id),
                    "program_opened" => assert!(opens.insert(id)),
                    _ => panic!("unexpected event"),
                }
                ok
            });
        }
        assert_eq!(installs.len(), 3);
        assert_eq!(installs[0], installs[1]);
        assert_ne!(installs[1], installs[2]);
        assert_eq!(opens.len(), 5);
        std::fs::remove_file(dir.join("usage-installation.id")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn crash_needs_a_matching_receipt_and_no_contact() {
        let mut r = Report::crash("0.0.1", Default::default());
        assert!(matches!(crash(&r), Delivery::Later { .. }));
        r.contact_ok = true;
        r.installation_fingerprint = fingerprint(true);
        assert!(matches!(crash(&r), Delivery::Later { .. }));
        let mut body = json!({ "reportId": r.report_id, "reference": "LT-12", "code":"already_received" });
        assert!(matches!(receipt(&r, Some((409, body.clone()))), Delivery::Filed { .. }));
        body["reportId"] = "another".into();
        assert!(matches!(receipt(&r, Some((201, body))), Delivery::Later { .. }));
    }
}
