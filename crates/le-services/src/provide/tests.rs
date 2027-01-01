use super::*;
use crate::testing::{FakeChecksum, FakeFileConverter, FakeIdentifier, FakeMapConverter};
use le_core::checksum::{Algorithm, Block, Order, Storage};

pub fn info(id: &str, source: ProviderSource, contract: u32) -> ProviderInfo {
    ProviderInfo { id: id.into(), name: id.into(), version: "1.0".into(), source, contract }
}

#[test]
fn a_checksum_method_that_cannot_be_used_says_why_in_the_providers_words() {
    let mut r = ServiceRegistry::new();
    r.add_checksum(info("fake/sum", ProviderSource::Extension, 1), Arc::new(FakeChecksum::new("fake-sum", 2))).unwrap();
    assert_eq!(r.checksum_unusable("fake-sum"), None);
    // Registered and not ready: the provider's own state message.
    r.set_state("fake/sum", ProviderState::NeedsConfiguration { message: "Enter the key".into() });
    assert_eq!(r.checksum_unusable("fake-sum"), Some("fake/sum needs to be configured: Enter the key".into()));
    // Offered and left out (not granted, changed, incompatible): the reason it was left out.
    r.note_unavailable(info("p/sum16", ProviderSource::Plugin { hash: "h".into() }, 1), ServiceKind::Checksum, "P is not granted.".into());
    assert_eq!(r.checksum_unusable("p/sum16"), Some("P is not granted.".into()));
    // Nobody offers it.
    assert!(r.checksum_unusable("gone/x").unwrap().contains("No checksum method gone/x is installed"));
    // A registry for blocks marks each of them, and keeps ready routines usable.
    r.set_state("fake/sum", ProviderState::Ready);
    let reg = r.checksum_registry_for(["fake-sum", "p/sum16", "gone/x"]);
    assert!(reg.get("fake-sum").is_some());
    assert_eq!(reg.unavailable_reason("p/sum16"), Some("P is not granted."));
    assert!(reg.unavailable_reason("gone/x").is_some());
    assert_eq!(reg.unavailable_reason("fake-sum"), None);
}

#[test]
fn the_extensions_ready_converters_declare_for_a_file_dialog_come_once_and_not_ready_ones_not_at_all() {
    let mut r = ServiceRegistry::new();
    r.add_file_converter(info("a", ProviderSource::Extension, 1), Arc::new(FakeFileConverter::new(&["zip", "hexdump"], true))).unwrap();
    r.add_file_converter(info("b", ProviderSource::Extension, 1), Arc::new(FakeFileConverter::new(&["hexdump", "abc"], true))).unwrap();
    r.add_file_converter(info("c", ProviderSource::Extension, 1), Arc::new(FakeFileConverter::new(&["late"], true))).unwrap();
    r.set_state("c", ProviderState::NeedsSignIn { message: String::new() });
    assert_eq!(r.ready_converter_extensions(ServiceKind::FileConvert), ["abc", "hexdump", "zip"]);
    assert!(r.ready_converter_extensions(ServiceKind::MapConvert).is_empty());
    assert!(r.ready_converter_extensions(ServiceKind::Detect).is_empty());
}

#[test]
fn providers_register_by_kind_and_are_removed_by_id() {
    let mut r = ServiceRegistry::new();
    assert!(r.is_empty());
    r.add_checksum(info("fake/sum", ProviderSource::Extension, 1), Arc::new(FakeChecksum::new("fake-sum", 2))).unwrap();
    r.add_identifier(info("fake/id", ProviderSource::Extension, 1), Arc::new(FakeIdentifier::answering(Ok(None)))).unwrap();
    r.add_file_converter(info("fake/hex", ProviderSource::BuiltIn, 1), Arc::new(FakeFileConverter::new(&["hex"], true))).unwrap();
    r.add_map_converter(info("fake/def", ProviderSource::BuiltIn, 1), Arc::new(FakeMapConverter::new(&["def"], true))).unwrap();
    assert_eq!(r.providers().len(), 4);
    // The same id again replaces rather than duplicates.
    r.add_checksum(info("fake/sum", ProviderSource::Extension, 1), Arc::new(FakeChecksum::new("fake-sum", 4))).unwrap();
    assert_eq!(r.checksums().len(), 1);
    r.remove_provider("fake/sum");
    assert!(r.checksums().is_empty() && r.providers().len() == 3);
}

#[test]
fn a_contract_this_editor_does_not_serve_is_not_registered_and_the_reason_is_kept() {
    let mut r = ServiceRegistry::new();
    let e = r.add_checksum(info("p/sum", ProviderSource::Plugin { hash: "h".into() }, 2), Arc::new(FakeChecksum::new("m", 2))).unwrap_err();
    assert!(e.contains("checksum contract 2") && e.contains("serves 1") && e.contains("newer LlandowEditor"), "{e}");
    assert!(r.checksums().is_empty());
    assert_eq!(r.unavailable().len(), 1);
    assert_eq!(r.unavailable()[0].kind, ServiceKind::Checksum);
    let e = r.add_checksum(info("p/old", ProviderSource::Extension, 0), Arc::new(FakeChecksum::new("m", 2))).unwrap_err();
    assert!(e.contains("no longer serves"), "{e}");
    // A converter's own contract wins over the one in the provider info.
    let mut c = FakeFileConverter::new(&["hex"], true);
    c.contract = 5;
    assert!(r.add_file_converter(info("x", ProviderSource::Extension, 1), Arc::new(c)).is_err());
    r.remove_provider("p/sum");
    assert_eq!(r.unavailable().len(), 2, "only that provider's notes go");
}

#[test]
fn provided_checksum_routines_join_a_core_registry_and_work() {
    let mut r = ServiceRegistry::new();
    r.add_checksum(info("fake/sum", ProviderSource::Extension, 1), Arc::new(FakeChecksum::new("fake-sum", 2))).unwrap();
    let registry = r.checksum_registry();
    assert_eq!(registry.methods().iter().map(|m| m.id.clone()).collect::<Vec<_>>(), vec!["fake-sum".to_string()]);
    let image = vec![1u8, 2, 3, 4, 0, 0];
    let block = Block::new(
        "b",
        Algorithm::Routine { id: "fake-sum".into(), params: serde_json::Value::Null },
        vec![0..4],
        Storage { offset: 4, order: Order::Big, with_complement: false },
    );
    let reports = le_core::checksum::verify(std::slice::from_ref(&block), &image, Default::default(), &registry);
    assert!(matches!(reports[0].status, le_core::checksum::Status::Invalid { .. }), "{:?}", reports[0].status);
}

#[test]
fn converters_are_found_by_extension_first_and_every_claimant_is_listed() {
    let mut r = ServiceRegistry::new();
    r.add_file_converter(info("a/sniff", ProviderSource::Extension, 1), Arc::new(FakeFileConverter::new(&[], true))).unwrap();
    r.add_file_converter(info("b/hex", ProviderSource::Extension, 1), Arc::new(FakeFileConverter::new(&["hex"], true))).unwrap();
    r.add_file_converter(info("c/s19", ProviderSource::Extension, 1), Arc::new(FakeFileConverter::new(&["s19"], true))).unwrap();
    r.add_file_converter(info("e/s19-no", ProviderSource::Extension, 1), Arc::new(FakeFileConverter::new(&["s19"], false))).unwrap();
    r.add_file_converter(info("d/hex-no", ProviderSource::Extension, 1), Arc::new(FakeFileConverter::new(&["hex"], false))).unwrap();
    let ids = |v: Vec<(ProviderInfo, Arc<dyn FileConverter>)>| v.into_iter().map(|(i, _)| i.id).collect::<Vec<_>>();
    // The extension match comes first; the others that recognise it follow in registration order;
    // one that does not recognise the file is out.
    assert_eq!(ids(r.file_converter_for("Dump.HEX", b"..")), vec!["b/hex", "a/sniff", "c/s19"]);
    assert_eq!(ids(r.file_converter_for("dump.s19", b"..")), vec!["c/s19", "a/sniff", "b/hex"]);
    assert_eq!(ids(r.file_converter_for("dump", b"..")), vec!["a/sniff", "b/hex", "c/s19"]);
    assert_eq!(ids(r.file_converter_for("C:\\x\\dump.hex", b"..")), ids(r.file_converter_for("dump.hex", b"..")), "stable");
    let mut m = ServiceRegistry::new();
    m.add_map_converter(info("m/def", ProviderSource::Extension, 1), Arc::new(FakeMapConverter::new(&["def"], true))).unwrap();
    assert_eq!(m.map_converter_for("a.def", b"").len(), 1);
    assert_eq!(m.map_converter_for("a.txt", b"").len(), 1, "recognised by content");
    assert_eq!(extension_of(".hidden"), "");
    assert_eq!(extension_of("a.b.Hex"), "hex");
}

#[test]
fn a_converted_file_needs_a_binary_within_the_limit() {
    assert!(ConvertedFile::default().check().unwrap_err().contains("no binary"));
    let ok = ConvertedFile { elements: vec![ConvertedElement { name: "a".into(), base_address: None, bytes: vec![0; 4] }], notes: vec![] };
    assert!(ok.check().is_ok());
}

/// A converter that counts how often it is asked.
struct Counting {
    asked: std::sync::atomic::AtomicUsize,
}

impl FileConverter for Counting {
    fn info(&self) -> ConverterInfo {
        ConverterInfo { name: "c".into(), extensions: vec!["hex".into()], description: String::new(), contract: 1 }
    }

    fn recognises(&self, _: &str, _: &[u8]) -> bool {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        true
    }

    fn convert(&self, _: &str, _: &[u8]) -> Result<ConvertedFile, String> {
        Err("no".into())
    }
}

#[test]
fn a_provider_is_ready_unless_a_state_says_otherwise() {
    let mut r = ServiceRegistry::new();
    r.add_checksum(info("p/sum", ProviderSource::Extension, 1), Arc::new(FakeChecksum::new("m-sum", 2))).unwrap();
    r.add_checksum(info("q/sum", ProviderSource::Extension, 1), Arc::new(FakeChecksum::new("q-sum", 2))).unwrap();
    assert_eq!(r.state_of("p/sum"), ProviderState::Ready);
    r.set_state("p/sum", ProviderState::NeedsSignIn { message: "P: sign in to use this".into() });
    assert_eq!(r.state_of("p/sum").label(), "needs sign-in");
    assert_eq!(r.state_of("p/sum").message(), Some("P: sign in to use this"));
    assert!(!r.state_of("p/sum").is_ready() && r.state_of("q/sum").is_ready());
    let ready = r.ready_checksums();
    assert_eq!(ready.ready.iter().map(|(i, _)| i.id.as_str()).collect::<Vec<_>>(), vec!["q/sum"]);
    assert_eq!(ready.skipped.len(), 1);
    assert_eq!(ready.skipped[0].message(), "p/sum needs you to sign in: P: sign in to use this");
    // The checksum registry built from ready providers leaves the other out.
    let (registry, skipped) = r.ready_checksum_registry();
    assert_eq!(registry.methods().iter().map(|m| m.id.clone()).collect::<Vec<_>>(), vec!["q-sum".to_string()]);
    assert_eq!(skipped.len(), 1);
    // The plain registry is unchanged: it still holds both.
    assert_eq!(r.checksum_registry().methods().len(), 2);
    assert_eq!(r.not_ready().len(), 1);
    // Ready again.
    r.set_state("p/sum", ProviderState::Ready);
    assert!(r.ready_checksums().skipped.is_empty() && r.not_ready().is_empty());
}

#[test]
fn each_state_has_a_label_and_a_message() {
    let all = [
        (ProviderState::Ready, "ready", None),
        (ProviderState::NeedsSignIn { message: "a".into() }, "needs sign-in", Some("a")),
        (ProviderState::NeedsConfiguration { message: "b".into() }, "needs configuration", Some("b")),
        (ProviderState::Unavailable { reason: "c".into() }, "unavailable", Some("c")),
    ];
    for (state, label, message) in all {
        assert_eq!((state.label(), state.message()), (label, message));
    }
    let skipped = |state| Skipped { provider: info("x", ProviderSource::Extension, 1), kind: ServiceKind::Identify, state };
    assert_eq!(
        skipped(ProviderState::NeedsConfiguration { message: "Server is not set".into() }).message(),
        "x needs to be configured: Server is not set"
    );
    assert_eq!(skipped(ProviderState::Unavailable { reason: "offline".into() }).message(), "x is not available: offline");
    assert_eq!(skipped(ProviderState::NeedsSignIn { message: String::new() }).message(), "x needs you to sign in.");
}

#[test]
fn a_provider_that_is_not_ready_is_never_called_and_is_reported_when_it_names_the_files_extension() {
    let counting = Arc::new(Counting { asked: Default::default() });
    let mut r = ServiceRegistry::new();
    r.add_file_converter(info("a/hex", ProviderSource::Extension, 1), counting.clone()).unwrap();
    r.add_file_converter(info("b/other", ProviderSource::Extension, 1), Arc::new(FakeFileConverter::new(&["s19"], true))).unwrap();
    r.set_state("a/hex", ProviderState::Unavailable { reason: "no network".into() });
    r.set_state("b/other", ProviderState::NeedsSignIn { message: "sign in".into() });
    let found = r.ready_file_converters_for("dump.hex", b"..");
    assert!(found.ready.is_empty());
    assert_eq!(found.skipped.iter().map(|s| s.provider.id.as_str()).collect::<Vec<_>>(), vec!["a/hex"], "only the one that names .hex");
    assert_eq!(counting.asked.load(std::sync::atomic::Ordering::SeqCst), 0, "a provider that is not ready is not asked");
    // Ready, it is asked and found.
    r.set_state("a/hex", ProviderState::Ready);
    assert_eq!(r.ready_file_converters_for("dump.hex", b"..").ready.len(), 1);
    assert_eq!(counting.asked.load(std::sync::atomic::Ordering::SeqCst), 1);
    // Map converters and identifiers follow the same rule.
    let mut m = ServiceRegistry::new();
    m.add_map_converter(info("m/def", ProviderSource::Extension, 1), Arc::new(FakeMapConverter::new(&["def"], true))).unwrap();
    m.add_identifier(info("i/id", ProviderSource::Extension, 1), Arc::new(FakeIdentifier::answering(Ok(None)))).unwrap();
    m.set_state("m/def", ProviderState::NeedsConfiguration { message: "x".into() });
    m.set_state("i/id", ProviderState::NeedsConfiguration { message: "x".into() });
    assert!(m.ready_map_converters_for("a.def", b"").ready.is_empty());
    assert_eq!(m.ready_map_converters_for("a.def", b"").skipped.len(), 1);
    assert!(m.ready_identifiers().ready.is_empty() && m.ready_identifiers().skipped.len() == 1);
    assert!(m.ready_detectors().ready.is_empty() && m.ready_detectors().skipped.is_empty());
}

#[test]
fn states_follow_extend_and_removal() {
    let mut a = ServiceRegistry::new();
    a.add_checksum(info("p/sum", ProviderSource::Extension, 1), Arc::new(FakeChecksum::new("m", 2))).unwrap();
    a.set_state("p/sum", ProviderState::Unavailable { reason: "r".into() });
    let mut b = ServiceRegistry::new();
    b.extend(&a);
    assert_eq!(b.state_of("p/sum").label(), "unavailable");
    b.remove_provider("p/sum");
    assert_eq!(b.state_of("p/sum"), ProviderState::Ready, "a removed provider's state goes with it");
    a.retain_providers(|_| false);
    assert!(a.not_ready().is_empty());
}
