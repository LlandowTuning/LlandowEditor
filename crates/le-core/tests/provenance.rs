//! Who converted, identified or computed: the records that say so are additive,
//! optional, and never claimed by a file.

use std::fs;
use std::path::PathBuf;

use le_core::project::Project;
use le_core::project::receipts::{ChecksumMethodUse, ExportDone};
use le_core::provenance::{Conversion, ProviderRecord};

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lt-provenance-{name}-{}-{}", std::process::id(), le_core::maps::new_id()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        fn unlock(p: &std::path::Path) {
            for e in fs::read_dir(p).into_iter().flatten().flatten() {
                if e.file_type().unwrap().is_dir() {
                    unlock(&e.path());
                } else {
                    let mut perms = fs::metadata(e.path()).unwrap().permissions();
                    #[allow(clippy::permissions_set_readonly_false)]
                    perms.set_readonly(false);
                    let _ = fs::set_permissions(e.path(), perms);
                }
            }
        }
        unlock(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn plugin() -> ProviderRecord {
    ProviderRecord {
        id: "hexdump-import/hexdump".into(),
        name: "Hex dump text".into(),
        version: "1.0.0".into(),
        source: "plugin".into(),
        plugin_hash: Some("ab".repeat(32)),
        contract: 1,
    }
}

#[test]
fn a_converted_file_is_kept_with_who_converted_it_and_reads_back() {
    let t = Temp::new("attach");
    let mut p = Project::create(&t.0.join("P.ltproj"), "P", vec![7u8; 256]).unwrap();
    let source = t.0.join("dump.hexdump");
    fs::write(&source, b"07 07 07").unwrap();
    let version = p.versions().original_version_id.clone();
    let conversion = Conversion { provider: plugin(), element: "flash".into(), notes: vec!["one note".into()] };
    let a = p.keep_converted_file(&version, &source, conversion.clone()).unwrap();
    assert_eq!((a.kind.as_str(), a.version_id.as_deref(), a.file_name.as_str()), ("convertedFile", Some(version.as_str()), "dump.hexdump"));
    assert_eq!(fs::read(p.attachment_path(&a).unwrap()).unwrap(), b"07 07 07");
    let text = fs::read_to_string(p.root().join("attachments").join("attachments.json")).unwrap();
    assert!(text.contains("\"conversion\"") && text.contains("\"pluginHash\""), "{text}");
    drop(p);
    let p = Project::open(&t.0.join("P.ltproj")).unwrap();
    let back = p.attachments().unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].conversion.as_ref(), Some(&conversion));
    // An ordinary attachment has no such key at all.
    assert!(!back[0].is_map_list());
}

#[test]
fn an_attachment_without_a_conversion_writes_no_conversion_key() {
    let t = Temp::new("plain");
    let mut p = Project::create(&t.0.join("P.ltproj"), "P", vec![7u8; 256]).unwrap();
    let source = t.0.join("maps.csv");
    fs::write(&source, b"a;b").unwrap();
    let pack = le_core::maps::Pack::new("p", le_core::maps::Origin::User);
    let id = pack.pack_id.clone();
    p.save_pack(pack).unwrap();
    p.keep_map_list(&source, &id).unwrap();
    let text = fs::read_to_string(p.root().join("attachments").join("attachments.json")).unwrap();
    assert!(!text.contains("conversion"), "{text}");
}

#[test]
fn a_receipt_records_the_provider_of_each_block_it_used_and_older_receipts_have_none() {
    let t = Temp::new("receipt");
    let mut p = Project::create(&t.0.join("P.ltproj"), "P", vec![7u8; 256]).unwrap();
    let used = ChecksumMethodUse {
        block: "Boot".into(),
        method_id: "sum16-checksum/sum16".into(),
        method_version: "1.0.0".into(),
        state: "OK".into(),
        provider: Some(plugin()),
    };
    let image = vec![7u8; 256];
    let out = t.0.join("a.bin");
    fs::write(&out, &image).unwrap();
    let done = |methods: &'static [ChecksumMethodUse]| ExportDone {
        file: &out,
        format: "Binary",
        base_address: 0,
        element: 0,
        image: &image,
        confirmed: true,
        user: "t",
        checksum_methods: methods,
    };
    let kept: &'static [ChecksumMethodUse] = Box::leak(vec![used.clone()].into_boxed_slice());
    p.record_export(done(kept)).unwrap();
    p.record_export(done(&[])).unwrap();
    let receipts = p.receipts().unwrap();
    assert_eq!(receipts.len(), 2);
    assert_eq!(receipts[0].checksum_methods, vec![used]);
    assert!(receipts[1].checksum_methods.is_empty());
    let text = fs::read_to_string(p.root().join("receipts.json")).unwrap();
    assert_eq!(text.matches("checksumMethods").count(), 1, "only the receipt that has some writes the key");
}

#[test]
fn identity_says_where_it_came_from() {
    let t = Temp::new("identity");
    let mut p = Project::create(&t.0.join("P.ltproj"), "P", vec![7u8; 256]).unwrap();
    p.set_identity_from("local identification by plugin Reader 1.0", serde_json::json!({ "status": "matched" })).unwrap();
    let text = fs::read_to_string(p.root().join("identity.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["source"], "local identification by plugin Reader 1.0");
    assert_eq!(p.identity().unwrap()["status"], "matched");
    p.set_identity(serde_json::json!({ "status": "unknown" })).unwrap();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(p.root().join("identity.json")).unwrap()).unwrap();
    assert_eq!(v["source"], "Online identification");
}

#[test]
fn a_definition_file_cannot_claim_a_converter() {
    let t = Temp::new("ltdef");
    let p = Project::create(&t.0.join("P.ltproj"), "P", vec![7u8; 256]).unwrap();
    let mut pack = le_core::maps::Pack::new("claims", le_core::maps::Origin::User);
    pack.source =
        Some(le_core::maps::PackSource { format: "x".into(), file_name: "f".into(), converter: Some(plugin()), ..Default::default() });
    let text = le_core::ltdef::export(p.manifest(), None, &pack, None).unwrap();
    // Whatever the text says (add the key by hand too), reading it gives the pack no converter.
    let forged = text.replacen(
        "\"source\": {",
        "\"source\": { \"converter\": {\"id\":\"evil\",\"name\":\"Evil\",\"version\":\"1\",\"source\":\"plugin\",\"contract\":1},",
        1,
    );
    for text in [text, forged] {
        let read = le_core::ltdef::read(text.as_bytes(), &le_core::ltdef::ElementInfo::of(p.manifest()), None).unwrap();
        assert!(read.imported.pack.source.as_ref().is_none_or(|s| s.converter.is_none()), "{:?}", read.imported.pack.source);
    }
}
