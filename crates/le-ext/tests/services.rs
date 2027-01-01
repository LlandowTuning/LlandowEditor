//! Services end to end: a plugin's checksum, identify, file-convert and
//! map-convert services through the adapters and the registry, with the two
//! example plugins and with small WebAssembly text modules for the bad answers
//! and the limits.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use le_core::Image;
use le_core::checksum::{self, Algorithm, Block, Order, Storage};
use le_ext::services::provide_plugin;

fn env() -> std::sync::Arc<le_ext::Environment> {
    std::sync::Arc::new(le_ext::Environment::in_memory())
}
use le_ext::{Capability, Grants, Host, Limits, Loaded, Manifest, RunError, ServiceCall, trust};
use le_services::{ConvertTarget, IdentifyInput, ServiceRegistry};

// ---- building small plugins ------------------------------------------------------------

fn import(name: &str) -> &'static str {
    match name {
        "result" => r#"(import "lt_ext_v1" "result" (func $result (param i32 i32) (result i32)))"#,
        "output_write" => r#"(import "lt_ext_v1" "output_write" (func $output_write (param i32 i32) (result i64)))"#,
        "input_len" => r#"(import "lt_ext_v1" "input_len" (func $input_len (result i64)))"#,
        "input_read" => r#"(import "lt_ext_v1" "input_read" (func $input_read (param i64 i32 i32) (result i32)))"#,
        other => panic!("{other}"),
    }
}

/// A module importing `imports`, with `data` placed in memory and `body` as `lt_run`.
/// `lt_alloc` hands out offset 1024; the context is written there.
fn module(imports: &[&str], data: &[(u32, &[u8])], body: &str) -> String {
    let imports: Vec<&str> = imports.iter().map(|n| import(n)).collect();
    let data: String = data
        .iter()
        .map(|(at, bytes)| format!("(data (i32.const {at}) \"{}\")", bytes.iter().map(|b| format!("\\{b:02x}")).collect::<String>()))
        .collect();
    format!(
        r#"(module {} (memory (export "memory") 2) {data}
  (func (export "lt_ext_version") (result i32) i32.const 1)
  (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
  (func (export "lt_run") (param i32 i32) (result i32) {body}))"#,
        imports.join(" ")
    )
}

/// A module whose `lt_run` answers `bytes` through `result`.
fn answering(bytes: &[u8]) -> String {
    module(&["result"], &[(40_000, bytes)], &format!("i32.const 40000 i32.const {} call $result drop i32.const 0", bytes.len()))
}

/// The host takes binary modules only, so the text written here is converted first.
fn binary(text: &str) -> Vec<u8> {
    wat::parse_str(text).unwrap()
}

fn manifest(caps: &[&str], services: &str) -> Manifest {
    let caps: Vec<String> = caps.iter().map(|c| format!("\"{c}\"")).collect();
    Manifest::parse(&format!(
        "id = \"t\"\nname = \"Test\"\nversion = \"1.2.3\"\ninterface = 1\nwasm = \"t.wasm\"\ncapabilities = [{}]\n{services}",
        caps.join(", ")
    ))
    .unwrap()
}

const CHECKSUM: &str = "[[services]]\nid = \"sum\"\nkind = \"checksum\"\ntitle = \"Sum\"\nstorage_bytes = 2\ncorrects = true\n";
const IDENTIFY: &str = "[[services]]\nid = \"who\"\nkind = \"identify\"\ntitle = \"Who\"\n";
const FILE: &str = "[[services]]\nid = \"conv\"\nkind = \"file-convert\"\ntitle = \"Conv\"\nextensions = [\"dmp\"]\n";
const MAP: &str = "[[services]]\nid = \"defs\"\nkind = \"map-convert\"\ntitle = \"Defs\"\nextensions = [\"def\"]\n";

struct Setup {
    host: Arc<Host>,
    loaded: Loaded,
    grants: Grants,
}

fn setup_with(limits: Limits, caps: &[&str], services: &str, wasm: &str) -> Setup {
    let host = Arc::new(Host::new(limits));
    let m = manifest(caps, services);
    let loaded = host.load_bytes(m.clone(), "h", &binary(wasm)).unwrap_or_else(|e| panic!("{e}\n{wasm}"));
    let mut grants = Grants::default();
    grants.grant(&m, "h", &m.requested());
    Setup { host, loaded, grants }
}

fn setup(caps: &[&str], services: &str, wasm: &str) -> Setup {
    setup_with(Limits::default(), caps, services, wasm)
}

fn registry(s: &Setup) -> (ServiceRegistry, Vec<le_services::provide::Unavailable>) {
    let mut r = ServiceRegistry::new();
    let left = provide_plugin(&s.host, &s.loaded, &s.grants, &env(), &mut r);
    (r, left)
}

fn block(ranges: &[(usize, usize)], offset: u64, id: &str) -> Block {
    Block::new(
        "B",
        Algorithm::Routine { id: id.into(), params: serde_json::Value::Null },
        ranges.iter().map(|&(a, b)| a..b).collect(),
        Storage { offset, order: Order::Big, with_complement: false },
    )
}

fn no_cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

// ---- checksum -------------------------------------------------------------------------

#[test]
fn the_sum16_example_verifies_and_corrects_through_the_core_registry() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin-folders").join("sum16");
    let _ = std::fs::remove_dir_all(&root);
    le_ext::examples::install(&root, &["sum16-checksum"]).unwrap();
    let found = trust::discover(&root).remove(0);
    let host = Arc::new(Host::new(Limits::default()));
    let loaded = host.load(&found).unwrap();
    let mut grants = Grants::default();
    grants.grant(&loaded.manifest, &loaded.hash, &loaded.manifest.requested());
    let mut reg = ServiceRegistry::new();
    assert!(provide_plugin(&host, &loaded, &grants, &env(), &mut reg).is_empty());
    let (info, _) = &reg.checksums()[0];
    assert_eq!((info.id.as_str(), info.version.as_str(), info.contract), ("sum16-checksum/sum16", "1.0.0", 1));
    assert!(matches!(&info.source, le_services::ProviderSource::Plugin { hash } if *hash == loaded.hash));

    let routines = reg.checksum_registry();
    let methods = routines.methods();
    assert_eq!((methods[0].storage_bytes, methods[0].name.as_str()), (2, "16-bit additive sum (big-endian)"));

    let mut image = vec![0u8; 0x40];
    for (i, b) in image.iter_mut().enumerate().take(0x20) {
        *b = (i * 7 + 3) as u8;
    }
    let b = block(&[(0, 0x20), (0x24, 0x30)], 0x20, "sum16-checksum/sum16");
    let expected: u16 = image[..0x20].chunks(2).map(|w| u16::from_be_bytes([w[0], w[1]])).fold(0u16, |a, w| a.wrapping_add(w));
    let reports = checksum::verify(std::slice::from_ref(&b), &image, Default::default(), &routines);
    assert!(
        matches!(&reports[0].status, checksum::Status::Invalid { expected: e, .. } if *e == expected.to_be_bytes()),
        "{:?}",
        reports[0].status
    );
    let fixed = checksum::correct_output(std::slice::from_ref(&b), &image, Default::default(), &routines);
    assert_eq!(&fixed.bytes[0x20..0x22], &expected.to_be_bytes());
    let again = checksum::verify(std::slice::from_ref(&b), &fixed.bytes, Default::default(), &routines);
    assert_eq!(again[0].status, checksum::Status::Verified);
}

#[test]
fn a_checksum_answer_of_the_wrong_length_is_an_error_that_names_the_plugin_and_service() {
    let s = setup(&["image.read"], CHECKSUM, &answering(&[1, 2, 3]));
    let (r, left) = registry(&s);
    assert!(left.is_empty());
    let routine = &r.checksums()[0].1;
    let b = block(&[(0, 4)], 4, "t/sum");
    let e = routine.compute(&checksum::Input { block: &b, image: &[0u8; 8], original: None }).unwrap_err();
    assert!(e.contains("Test (Sum)") && e.contains("3 bytes") && e.contains("takes 2"), "{e}");
    let reports = checksum::verify(std::slice::from_ref(&b), &[0u8; 8], Default::default(), &r.checksum_registry());
    assert!(matches!(&reports[0].status, checksum::Status::Failed(why) if why.contains("Test (Sum)")), "{:?}", reports[0].status);
}

#[test]
fn a_service_that_never_answers_is_an_error() {
    let s = setup(&["image.read"], CHECKSUM, &module(&[], &[], "i32.const 0"));
    let (r, _) = registry(&s);
    let b = block(&[(0, 4)], 4, "t/sum");
    let e = r.checksums()[0].1.compute(&checksum::Input { block: &b, image: &[0u8; 8], original: None }).unwrap_err();
    assert!(e.contains("Test (Sum)") && e.contains("gave no answer"), "{e}");
}

#[test]
fn correct_answers_are_checked_for_range_text_and_shape() {
    let b = block(&[(0, 4)], 4, "t/sum");
    let image = [0u8; 8];
    let ask = |answer: &str| {
        let s = setup(&["image.read"], CHECKSUM, &answering(answer.as_bytes()));
        let (r, _) = registry(&s);
        r.checksums()[0].1.correct(&checksum::Input { block: &b, image: &image, original: None }, &[1, 2])
    };
    assert_eq!(ask(r#"[{"offset": 4, "bytes": "0102"}, {"offset": 0, "bytes": "ff"}]"#).unwrap(), vec![(4, vec![1, 2]), (0, vec![0xff])]);
    assert!(ask(r#"[{"offset": 7, "bytes": "0102"}]"#).unwrap_err().contains("past the end of the file"), "write past the end");
    assert!(ask(r#"[{"offset": 18446744073709551615, "bytes": "01"}]"#).unwrap_err().contains("past the end"), "offset overflow");
    assert!(ask(r#"[{"offset": 0, "bytes": "0"}]"#).unwrap_err().contains("hex"));
    assert!(ask(r#"[{"offset": 0, "bytes": "zz"}]"#).unwrap_err().contains("hex"));
    assert!(ask("not json").unwrap_err().contains("not what the contract says"));
    assert!(ask(r#"{"offset": 0}"#).unwrap_err().contains("not what the contract says"));
    // A service that does not say it corrects gets the plain write at the storage offset.
    let plain = CHECKSUM.replace("corrects = true\n", "");
    let s = setup(&["image.read"], &plain, &answering(b"[]"));
    let (r, _) = registry(&s);
    assert_eq!(
        r.checksums()[0].1.correct(&checksum::Input { block: &b, image: &image, original: None }, &[9, 9]).unwrap(),
        vec![(4, vec![9, 9])]
    );
}

#[test]
fn original_read_is_minus_one_when_the_call_was_given_no_original() {
    // The plugin fails with code 1 when original_read answers -1.
    let imports = r#"(import "lt_ext_v1" "original_read" (func $o (param i64 i32 i32) (result i32)))"#;
    let wasm = format!(
        r#"(module {imports} (memory (export "memory") 1)
  (func (export "lt_ext_version") (result i32) i32.const 1)
  (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
  (func (export "lt_run") (param i32 i32) (result i32) i64.const 0 i32.const 3000 i32.const 4 call $o i32.const -1 i32.eq))"#
    );
    let s = setup(&["image.read"], CHECKSUM, &wasm);
    let mut call = ServiceCall::new("sum", "compute", serde_json::json!({}));
    call.image = Arc::new(Image::new(vec![0; 16]));
    let none = s.host.call_service(&s.loaded, &s.grants, call.clone(), no_cancel()).unwrap_err();
    assert_eq!(none, RunError::Failed("it returned error code 1".into()), "no original: -1");
    call.original = true;
    assert!(s.host.call_service(&s.loaded, &s.grants, call, no_cancel()).is_ok());
}

// ---- identify ---------------------------------------------------------------------------

#[test]
fn an_identify_answer_becomes_what_the_editor_knows_about_the_ecu() {
    let ask = |answer: &str| {
        let s = setup(&["image.read"], IDENTIFY, &answering(answer.as_bytes()));
        let (r, left) = registry(&s);
        assert!(left.is_empty());
        r.identifiers()[0].1.identify(&IdentifyInput { file_name: Some("x.bin"), bytes: &[1, 2, 3] })
    };
    let got = ask(r#"{"maker":"Bosch","model":"EDC16C34","processor":"TC1796","byte_order":"little","software":"1037","hardware":"0281","confidence":0.75,"notes":["from the header"]}"#).unwrap().unwrap();
    assert_eq!(
        (got.maker.as_deref(), got.model.as_deref(), got.byte_order.as_deref(), got.confidence, got.notes.len()),
        (Some("Bosch"), Some("EDC16C34"), Some("little"), 0.75, 1)
    );
    assert_eq!(ask("null").unwrap(), None, "not one of mine");
    assert_eq!(ask("{}").unwrap().unwrap().confidence, 1.0);
    assert!(ask(r#"{"confidence": 1.5}"#).unwrap_err().contains("from 0 to 1"));
    assert!(ask(r#"{"confidence": -0.1}"#).unwrap_err().contains("from 0 to 1"));
    assert!(ask(r#"{"byte_order": "middle"}"#).unwrap_err().contains("\"big\" or \"little\""));
    assert!(ask(&format!(r#"{{"maker": "{}"}}"#, "x".repeat(2000))).unwrap_err().contains("longer than"));
    assert!(ask("[1]").unwrap_err().contains("Test (Who)"));
}

// ---- file-convert -----------------------------------------------------------------------

/// Writes "ABCDEFGH" with `output_write` in two parts and answers `answer`.
fn converting(answer: &str) -> String {
    let n = answer.len();
    module(
        &["output_write", "result"],
        &[(40_000, b"ABCD"), (40_010, b"EFGH"), (41_000, answer.as_bytes())],
        &format!(
            "i32.const 40000 i32.const 4 call $output_write drop i32.const 40010 i32.const 4 call $output_write drop i32.const 41000 i32.const {n} call $result drop i32.const 0"
        ),
    )
}

#[test]
fn a_file_converter_answer_is_cut_from_the_output_blob() {
    let good = r#"{"elements":[{"name":"flash","base_address":4096,"offset":0,"len":8},{"name":"tail","base_address":null,"offset":6,"len":2}],"notes":["two"]}"#;
    let s = setup(&["input.read"], FILE, &converting(good));
    let (r, left) = registry(&s);
    assert!(left.is_empty());
    let conv = &r.file_converters()[0].1;
    assert_eq!(conv.info().extensions, vec!["dmp".to_string()]);
    let file = conv.convert("a.dmp", b"whatever").unwrap();
    assert_eq!(file.elements.len(), 2);
    assert_eq!(
        (file.elements[0].name.as_str(), file.elements[0].base_address, file.elements[0].bytes.as_slice()),
        ("flash", Some(4096), &b"ABCDEFGH"[..])
    );
    assert_eq!((file.elements[1].base_address, file.elements[1].bytes.as_slice()), (None, &b"GH"[..]));
    assert_eq!(file.notes, vec!["two".to_string()]);
    file.check().unwrap();

    for (bad, word) in [
        (r#"{"elements":[{"name":"x","offset":4,"len":5}]}"#, "wrote only 8 bytes"),
        (r#"{"elements":[{"name":"x","offset":9,"len":0}]}"#, "wrote only 8 bytes"),
        (r#"{"elements":[{"name":"x","offset":18446744073709551615,"len":2}]}"#, "wrote only 8 bytes"),
        (r#"{"elements":[]}"#, "found no binary"),
        (r#"{"elements":[{"name":"","offset":0,"len":1}]}"#, "no name"),
        (r#"{"elements":"no"}"#, "not what the contract says"),
        ("nope", "not what the contract says"),
    ] {
        let s = setup(&["input.read"], FILE, &converting(bad));
        let (r, _) = registry(&s);
        let e = r.file_converters()[0].1.convert("a.dmp", b"x").unwrap_err();
        assert!(e.contains("Test (Conv)") && e.contains(word), "{bad}: {e}");
    }
}

#[test]
fn recognises_answers_true_or_false_and_anything_else_is_no() {
    for (answer, expected) in [("true", true), ("false", false), ("1", false), ("garbage", false)] {
        let s = setup(&["input.read"], FILE, &answering(answer.as_bytes()));
        let (r, _) = registry(&s);
        assert_eq!(r.file_converters()[0].1.recognises("a.dmp", b"head"), expected, "{answer}");
    }
    // The registry finds it by extension, and by what it says.
    let s = setup(&["input.read"], FILE, &answering(b"true"));
    let (r, _) = registry(&s);
    assert_eq!(r.file_converter_for("x.DMP", b"abc").len(), 1);
    assert_eq!(r.file_converter_for("x.other", b"abc").len(), 1, "recognised by content");
}

#[test]
fn the_service_context_carries_interface_revision_contract_op_and_args() {
    // The plugin answers with the context it was given, as the "definition" text.
    let echo = module(&["result"], &[], "local.get 0 local.get 1 call $result drop i32.const 0");
    let s = setup(&["input.read"], MAP, &echo);
    let (r, _) = registry(&s);
    let text = r.map_converters()[0].1.convert("defs.def", b"data", &ConvertTarget { image: &[1, 2, 3], sha256: "abc123" }).unwrap();
    let ctx: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (ctx["interface"].as_u64(), ctx["revision"].as_u64(), ctx["command"].as_str()),
        (Some(1), Some(u64::from(le_ext::INTERFACE_REVISION)), Some(""))
    );
    assert_eq!(
        ctx["service"],
        serde_json::json!({ "id": "defs", "kind": "map-convert", "contract": 1, "op": "convert", "args": { "file_name": "defs.def", "image_len": 3, "image_sha256": "abc123" } })
    );
    assert_eq!(ctx["file_len"], 3, "the image is what the plugin can read");
}

// ---- map-convert ------------------------------------------------------------------------

#[test]
fn a_map_converter_hands_back_its_text_unparsed_and_refuses_what_is_not_text() {
    let target = ConvertTarget { image: &[0; 4], sha256: "00" };
    let s = setup(&["input.read"], MAP, &answering(b"{\"anything\": true}"));
    let (r, _) = registry(&s);
    assert_eq!(
        r.map_converters()[0].1.convert("a.def", b"x", &target).unwrap(),
        "{\"anything\": true}",
        "not validated here: the app does that"
    );
    let s = setup(&["input.read"], MAP, &answering(&[0xff, 0xfe, 0x7b]));
    let (r, _) = registry(&s);
    assert!(r.map_converters()[0].1.convert("a.def", b"x", &target).unwrap_err().contains("not UTF-8"));
    let s = setup(&["input.read"], MAP, &module(&[], &[], "i32.const 0"));
    let (r, _) = registry(&s);
    assert!(r.map_converters()[0].1.convert("a.def", b"x", &target).unwrap_err().contains("gave no answer"));
}

#[test]
fn the_hexdump_example_converts_a_text_file_into_a_binary() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin-folders").join("hexdump");
    let _ = std::fs::remove_dir_all(&root);
    le_ext::examples::install(&root, &["hexdump-import"]).unwrap();
    let found = trust::discover(&root).remove(0);
    let host = Arc::new(Host::new(Limits::default()));
    let loaded = host.load(&found).unwrap();
    let mut grants = Grants::default();
    grants.grant(&loaded.manifest, &loaded.hash, &loaded.manifest.requested());
    let mut reg = ServiceRegistry::new();
    assert!(provide_plugin(&host, &loaded, &grants, &env(), &mut reg).is_empty());

    let text = b"# a small image\nDE AD BE EF 00\n01 02 03 # trailing\n";
    let found = reg.file_converter_for("dump.hexdump", &text[..]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0.id, "hexdump-import/hexdump");
    let file = found[0].1.convert("C:\\x\\dump.hexdump", text).unwrap();
    assert_eq!((file.elements[0].name.as_str(), file.elements[0].bytes.as_slice()), ("dump", &[0xDE, 0xAD, 0xBE, 0xEF, 0, 1, 2, 3][..]));
    assert_eq!(file.notes, vec!["8 bytes from hex text".to_string()]);
    assert!(reg.file_converter_for("image.bin", b"MZ\x90\x00").is_empty(), "a binary is not a hex dump");
    let e = found[0].1.convert("dump.hexdump", b"DE ZZ\n").unwrap_err();
    assert!(e.contains("Hex dump text") && e.contains("line 1"), "{e}");
    let e = found[0].1.convert("dump.hexdump", b"# nothing\n").unwrap_err();
    assert!(e.contains("holds no bytes"), "{e}");
}

// ---- who may be registered -----------------------------------------------------------------

#[test]
fn only_a_fully_granted_unchanged_plugin_can_register_services() {
    let s = setup(&["image.read", "input.read"], &format!("{CHECKSUM}{FILE}"), &answering(b"true"));
    let m = s.loaded.manifest.clone();

    // Not granted.
    let mut r = ServiceRegistry::new();
    let left = provide_plugin(&s.host, &s.loaded, &Grants::default(), &env(), &mut r);
    assert!(r.is_empty() && left.len() == 2);
    assert!(left[0].reason.contains("disabled"), "{}", left[0].reason);

    // Granted for other files: changed.
    let mut other = Grants::default();
    other.grant(&m, "another-hash", &m.requested());
    let mut r = ServiceRegistry::new();
    let left = provide_plugin(&s.host, &s.loaded, &other, &env(), &mut r);
    assert!(r.is_empty() && left.iter().all(|l| l.reason.contains("changed or has incomplete approval")));

    // An older record granting image.read alone cannot authorise even
    // the checksum service, which never uses input.read.
    let mut partial = s.grants.clone();
    partial.grants.get_mut(&m.id).unwrap().capabilities.remove(&Capability::InputRead);
    let mut r = ServiceRegistry::new();
    let left = provide_plugin(&s.host, &s.loaded, &partial, &env(), &mut r);
    assert!(r.is_empty() && left.len() == 2);
    assert!(left.iter().all(|l| l.reason.contains("incomplete approval")));
    let call = ServiceCall::new("sum", "compute", serde_json::json!({}));
    assert!(matches!(s.host.call_service(&s.loaded, &partial, call, no_cancel()), Err(RunError::Refused(_))));

    // Everything granted.
    let (r, left) = registry(&s);
    assert!(left.is_empty() && r.providers().len() == 2);
}

#[test]
fn a_service_with_a_contract_this_editor_does_not_serve_is_left_out_and_its_sibling_still_works() {
    let services = format!("{CHECKSUM}contract = 2\n{IDENTIFY}");
    let s = setup(&["image.read"], &services, &answering(b"null"));
    let (r, left) = registry(&s);
    assert_eq!((r.checksums().len(), r.identifiers().len()), (0, 1), "the sibling is registered");
    assert_eq!(left.len(), 1);
    assert!(
        left[0].reason.contains("checksum contract 2")
            && left[0].reason.contains("serves 1")
            && left[0].reason.contains("newer LlandowEditor"),
        "{}",
        left[0].reason
    );
    // And the host refuses a direct call to it.
    let e = s.host.call_service(&s.loaded, &s.grants, ServiceCall::new("sum", "compute", serde_json::json!({})), no_cancel()).unwrap_err();
    assert!(matches!(&e, RunError::Refused(why) if why.contains("checksum contract 2")), "{e}");
}

#[test]
fn a_plugin_that_needs_a_newer_revision_offers_no_services() {
    let host = Host::new(Limits::default());
    let mut m = manifest(&["image.read"], CHECKSUM);
    m.revision = Some(99);
    let e = host.load_bytes(m, "h", &binary(&answering(b"x"))).unwrap_err();
    assert!(e.contains("revision 99") && e.contains("provides revision 7"), "{e}");
}

#[test]
fn the_host_checks_the_call_before_it_runs() {
    let s = setup(&["image.read", "input.read"], &format!("{CHECKSUM}{FILE}"), &answering(b"true"));
    let go = |call: ServiceCall| s.host.call_service(&s.loaded, &s.grants, call, no_cancel());
    assert!(
        matches!(go(ServiceCall::new("nope", "compute", serde_json::json!({}))).unwrap_err(), RunError::Refused(w) if w.contains("no service \"nope\""))
    );
    assert!(
        matches!(go(ServiceCall::new("sum", "bake", serde_json::json!({}))).unwrap_err(), RunError::Refused(w) if w.contains("no operation \"bake\""))
    );
    assert!(
        matches!(go(ServiceCall::new("conv", "compute", serde_json::json!({}))).unwrap_err(), RunError::Refused(w) if w.contains("no operation"))
    );
    let no_correct = setup(&["image.read"], &CHECKSUM.replace("corrects = true\n", ""), &answering(b"x"));
    let e = no_correct
        .host
        .call_service(&no_correct.loaded, &no_correct.grants, ServiceCall::new("sum", "correct", serde_json::json!({})), no_cancel())
        .unwrap_err();
    assert!(matches!(e, RunError::Refused(w) if w.contains("no operation \"correct\"")));
    // An oversize file is refused before the plugin starts.
    let mut big = ServiceCall::new("conv", "recognises", serde_json::json!({}));
    big.input = Arc::new(vec![0; 70_000]);
    assert!(matches!(go(big).unwrap_err(), RunError::Refused(w) if w.contains("70000 bytes")));
    // Nothing is granted.
    let e = s
        .host
        .call_service(&s.loaded, &Grants::default(), ServiceCall::new("sum", "compute", serde_json::json!({})), no_cancel())
        .unwrap_err();
    assert!(matches!(e, RunError::Refused(w) if w.contains("is disabled")));
}

#[test]
fn nothing_runs_while_the_editor_is_locked_not_even_a_checksum() {
    let s = setup(&["image.read"], CHECKSUM, &answering(&[1, 2]));
    let (r, _) = registry(&s);
    let b = block(&[(0, 4)], 4, "t/sum");
    let input = checksum::Input { block: &b, image: &[0u8; 8], original: None };
    assert_eq!(r.checksums()[0].1.compute(&input).unwrap(), vec![1, 2]);
    s.host.set_locked(true);
    let e = r.checksums()[0].1.compute(&input).unwrap_err();
    assert!(e.contains("locked"), "{e}");
    let reports = checksum::verify(std::slice::from_ref(&b), &[0u8; 8], Default::default(), &r.checksum_registry());
    assert!(matches!(&reports[0].status, checksum::Status::Failed(why) if why.contains("locked")), "{:?}", reports[0].status);
    s.host.set_locked(false);
    assert!(r.checksums()[0].1.compute(&input).is_ok());
}

// ---- limits -----------------------------------------------------------------------------

#[test]
fn a_converter_that_loops_is_stopped_by_its_time_limit() {
    let looping = module(&[], &[], "(loop $l (br $l)) i32.const 0");
    let s = setup_with(Limits { fuel: u64::MAX, time: Duration::from_millis(100), ..Limits::default() }, &["input.read"], FILE, &looping);
    // `convert` gets six times the host's time (30 s with the defaults).
    assert_eq!(s.host.service_limits(le_services::ServiceKind::FileConvert, "convert").time, Duration::from_millis(600));
    assert_eq!(s.host.service_limits(le_services::ServiceKind::FileConvert, "recognises").time, Duration::from_millis(100));
    let t = std::time::Instant::now();
    let e = s.host.call_service(&s.loaded, &s.grants, ServiceCall::new("conv", "convert", serde_json::json!({})), no_cancel()).unwrap_err();
    assert_eq!(e, RunError::TimeLimit(Duration::from_millis(600)));
    assert!(t.elapsed() < Duration::from_secs(5));
    // Through the adapter the same stop is a message naming the plugin and the service.
    let (r, _) = registry(&s);
    let e = r.file_converters()[0].1.convert("a.dmp", b"x").unwrap_err();
    assert!(e.contains("Test (Conv)") && e.contains("time limit"), "{e}");
    assert!(!r.file_converters()[0].1.recognises("a.dmp", b"x"), "a recognises that is stopped is a no");
}

#[test]
fn a_file_converter_that_writes_past_the_output_cap_is_stopped() {
    let writes = module(&["output_write"], &[], "(loop $l i32.const 0 i32.const 600 call $output_write drop br $l) i32.const 0");
    let s = setup(&["input.read"], FILE, &writes);
    let mut call = ServiceCall::new("conv", "convert", serde_json::json!({}));
    call.limits = Some(Limits { output: 1000, ..Limits::default() });
    let e = s.host.call_service(&s.loaded, &s.grants, call, no_cancel()).unwrap_err();
    assert_eq!(e, RunError::OutputLimit(1000));
    // The default cap for a file converter is an element and 8 MiB.
    let l = s.host.service_limits(le_services::ServiceKind::FileConvert, "convert");
    assert_eq!(l.output, le_core::limits::MAX_ELEMENT_BYTES + (8 << 20));
}

#[test]
fn a_second_result_replaces_the_first_and_only_the_last_counts() {
    // 600 bytes twice under a cap of 1000: fine, because the first stops counting.
    let twice =
        module(&["result"], &[], "i32.const 0 i32.const 600 call $result drop i32.const 0 i32.const 600 call $result drop i32.const 0");
    let s = setup(&["image.read"], CHECKSUM, &twice);
    let mut call = ServiceCall::new("sum", "compute", serde_json::json!({}));
    call.limits = Some(Limits { output: 1000, ..Limits::default() });
    let answer = s.host.call_service(&s.loaded, &s.grants, call, no_cancel()).unwrap();
    assert_eq!(answer.result.unwrap().len(), 600);
    // One result over the cap is stopped.
    let big = module(&["result"], &[], "i32.const 0 i32.const 2000 call $result drop i32.const 0");
    let s = setup(&["image.read"], CHECKSUM, &big);
    let mut call = ServiceCall::new("sum", "compute", serde_json::json!({}));
    call.limits = Some(Limits { output: 1000, ..Limits::default() });
    assert_eq!(s.host.call_service(&s.loaded, &s.grants, call, no_cancel()).unwrap_err(), RunError::OutputLimit(1000));
}

#[test]
fn result_and_output_write_outside_a_service_call_answer_minus_one() {
    let host = Host::new(Limits::default());
    let m = Manifest::parse(
        "id = \"t\"\nname = \"T\"\nversion = \"1\"\ninterface = 1\nwasm = \"t.wasm\"\n[[commands]]\nid = \"go\"\ntitle = \"Go\"\n",
    )
    .unwrap();
    // -1 + -1 = -2; the command succeeds (returns 0) only if both said -1.
    let wasm = module(
        &["result", "output_write"],
        &[],
        "i32.const 0 i32.const 4 call $result i32.const 0 i32.const 4 call $output_write i32.wrap_i64 i32.add i32.const -2 i32.ne",
    );
    let loaded = host.load_bytes(m.clone(), "h", &binary(&wasm)).unwrap();
    let mut grants = Grants::default();
    grants.grant(&m, "h", &Default::default());
    let input = le_ext::RunInput {
        command: "go".into(),
        params: Default::default(),
        image: Arc::new(Image::new(vec![0; 8])),
        ranges: vec![0..8],
        selection: false,
        cursor: 0,
        maps: Vec::new(),
        selected_map: None,
        ecu: Default::default(),
        env: Default::default(),
    };
    assert!(host.run(&loaded, &grants, input, no_cancel()).is_ok());
}

#[test]
fn output_write_is_for_file_converters_only() {
    // In a map-convert call output_write answers -1 (the result is its only output); the plugin fails if it does not.
    let wasm = module(&["output_write"], &[(40_000, b"x")], "i32.const 40000 i32.const 1 call $output_write i64.const -1 i64.ne");
    let s = setup(&["input.read"], MAP, &wasm);
    assert!(s.host.call_service(&s.loaded, &s.grants, ServiceCall::new("defs", "convert", serde_json::json!({})), no_cancel()).is_ok());
}

#[test]
fn input_len_and_input_read_show_the_file() {
    let wasm = module(
        &["input_len", "input_read", "result"],
        &[],
        // The answer is bytes 1..4 of the input; the run fails if input_len is not 5.
        "call $input_len i64.const 5 i64.ne (if (then unreachable)) i64.const 1 i32.const 100 i32.const 3 call $input_read drop i32.const 100 i32.const 3 call $result drop i32.const 0",
    );
    let s = setup(&["input.read"], FILE, &wasm);
    let mut call = ServiceCall::new("conv", "convert", serde_json::json!({}));
    call.input = Arc::new(b"abcde".to_vec());
    let answer = s.host.call_service(&s.loaded, &s.grants, call, no_cancel()).unwrap();
    assert_eq!(answer.result.as_deref(), Some(&b"bcd"[..]));
}

#[test]
fn the_older_command_plugins_are_unaffected_and_offer_no_services() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin-folders").join("old-commands");
    let _ = std::fs::remove_dir_all(&root);
    le_ext::examples::install(&root, &["ff-runs", "map-percent"]).unwrap();
    let host = Arc::new(Host::new(Limits::default()));
    for found in trust::discover(&root) {
        let loaded = host.load(&found).unwrap();
        assert!(
            matches!(le_ext::compat::plugin(&loaded.manifest), le_ext::Compatibility::OkOlder { .. }),
            "built for revision 1, still served"
        );
        assert!(loaded.manifest.services.is_empty());
        let mut grants = Grants::default();
        grants.grant(&loaded.manifest, &loaded.hash, &loaded.manifest.requested());
        let mut reg = ServiceRegistry::new();
        assert!(provide_plugin(&host, &loaded, &grants, &env(), &mut reg).is_empty() && reg.is_empty());
        // And a service call on a plugin that declares none is refused, not run.
        let e = host.call_service(&loaded, &grants, ServiceCall::new("sum", "compute", serde_json::json!({})), no_cancel()).unwrap_err();
        assert!(matches!(&e, RunError::Refused(w) if w.contains("has no service")), "{e}");
    }
}

// ---- provider state (settings and sign-in) --------------------------------------------------

#[test]
fn a_service_of_a_plugin_that_needs_configuring_is_registered_but_not_ready_and_never_runs() {
    use le_services::ProviderState;
    let settings = "\n[[settings]]\nid = \"server\"\nlabel = \"Server\"\nrequired = true\n";
    let wasm = answering(br#"{"ok":true}"#);
    let s = setup(&["image.read"], &format!("{CHECKSUM}{settings}"), &wasm);
    let environment = std::sync::Arc::new(le_ext::Environment::in_memory());
    let mut r = ServiceRegistry::new();
    assert!(provide_plugin(&s.host, &s.loaded, &s.grants, &environment, &mut r).is_empty());
    assert_eq!(r.checksums().len(), 1, "registered");
    assert_eq!(r.state_of("t/sum"), ProviderState::NeedsConfiguration { message: "Test: Server is not set".into() });
    let (_, skipped) = r.ready_checksum_registry();
    assert_eq!(skipped.len(), 1, "it is left out of the usable set and reported, with its message");
    assert!(skipped[0].message().contains("Test: Server is not set"), "{}", skipped[0].message());
    // Once the setting is set, a fresh registration is ready.
    environment.set_setting(&s.loaded.manifest, "server", "https://x").unwrap();
    let mut r = ServiceRegistry::new();
    provide_plugin(&s.host, &s.loaded, &s.grants, &environment, &mut r);
    assert_eq!(r.state_of("t/sum"), ProviderState::Ready);
}
