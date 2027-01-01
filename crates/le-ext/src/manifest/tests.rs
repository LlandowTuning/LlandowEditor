use super::*;

const GOOD: &str = r#"
id = "demo"
name = "Demo"
version = "1.0.0"
interface = 1
wasm = "demo.wasm"
capabilities = ["image.read", "log"]

[[commands]]
id = "go"
title = "Go"
kind = "detector"
params = [{ id = "n", label = "N", default = "4" }]
"#;

#[test]
fn parses_and_lists_capabilities() {
    let m = Manifest::parse(GOOD).unwrap();
    assert_eq!(m.requested().into_iter().collect::<Vec<_>>(), vec![Capability::ImageRead, Capability::Log]);
    assert_eq!(m.command("go").unwrap().kind, Kind::Detector);
    assert_eq!(m.command("go").unwrap().params[0].default, "4");
}

const RIBBON: &str = r#"
[ribbon]
title = "Map tools"

[[ribbon.groups]]
title = "Analysis"
commands = [{ command = "go", label = "Find runs", icon = "find" }]
"#;

#[test]
fn the_ribbon_is_optional_and_round_trips_without_changing_commands_or_permissions() {
    let plain = Manifest::parse(GOOD).unwrap();
    assert!(plain.ribbon.is_none());
    assert!(!toml::to_string(&plain).unwrap().contains("ribbon"));

    let text = format!("{GOOD}{RIBBON}");
    let m = Manifest::parse(&text).unwrap();
    assert_eq!(m.requested(), plain.requested());
    assert_eq!(m.commands, plain.commands);
    assert_eq!(Manifest::parse(&toml::to_string(&m).unwrap()).unwrap(), m);
    let tab = m.ribbon.as_ref().unwrap();
    assert_eq!(tab.title, "Map tools");
    assert_eq!(tab.groups[0].title, "Analysis");
    let button = &tab.groups[0].commands[0];
    assert_eq!(button.command, "go");
    assert_eq!(button.icon.as_deref(), Some("find"));
    assert_eq!(button.label.as_deref(), Some("Find runs"));
    let minimal = with(&text, r#", label = "Find runs", icon = "find""#, "").unwrap().ribbon.unwrap();
    assert_eq!(minimal.groups[0].commands, [RibbonButton { command: "go".into(), label: None, icon: None }]);
}

#[test]
fn a_ribbon_only_links_to_known_commands_once_and_uses_editor_icons() {
    let text = format!("{GOOD}{RIBBON}");
    let check = |from: &str, to: &str, expected: &str| {
        let e = with(&text, from, to).unwrap_err();
        assert!(e.contains(expected), "{e}");
    };
    check("\"go\",", "\"other\",", "unknown command");
    check("\"find\"", "\"find.svg\"", "unknown icon");
    check("icon =", "action =", "unknown field");
    check("Map tools", "  ", "title");
    check("Analysis", "Analysis\\n2", "group title");
    check("Find runs", "", "label");
    check("Find runs", &"a".repeat(33), "label");
    check("\"find\" }]", "\"find\" }, { command = \"go\" }]", "used twice");
    let duplicate = format!("{text}\n[[ribbon.groups]]\ntitle = \"Other\"\ncommands = [{{ command = \"go\" }}]");
    assert!(Manifest::parse(&duplicate).unwrap_err().contains("command \"go\" is used twice"));
    assert!(with(&duplicate, "Other", " ANALYSIS ").unwrap_err().contains("group title"));
    let service = format!("{WITH_SERVICES}{RIBBON}");
    assert!(with(&service, "\"go\"", "\"sum\"").unwrap_err().contains("unknown command"));
    for icon in RIBBON_ICONS {
        with(&text, "\"find\"", &format!("\"{icon}\"")).unwrap();
    }
}

#[test]
fn ribbon_groups_and_buttons_have_bounded_counts_and_labels() {
    let tab = |groups: usize, buttons: usize| {
        let mut text = format!("{GOOD}\n[ribbon]\ntitle = \"Tools\"\ngroups = [\n");
        let mut commands = String::new();
        for i in 0..groups {
            text.push_str(&format!("{{ title = \"Group {i}\", commands = ["));
            for j in 0..buttons {
                text.push_str(&format!("{{ command = \"cmd{i}_{j}\" }},"));
                commands.push_str(&format!("[[commands]]\nid = \"cmd{i}_{j}\"\ntitle = \"Run {j}\"\n"));
            }
            text.push_str("] },\n");
        }
        Manifest::parse(&format!("{text}]\n{commands}"))
    };
    assert!(tab(6, 6).is_ok());
    for n in [0, 7] {
        assert!(tab(n, 1).unwrap_err().contains("1 to 6 groups"));
        assert!(tab(1, n).unwrap_err().contains("1 to 6 commands"));
    }
    let fallback = format!("{GOOD}{RIBBON}").replace(r#", label = "Find runs""#, "");
    assert!(with(&fallback, "\"Go\"", "\" \"").unwrap_err().contains("label"));
    assert!(with(&fallback, "\"Go\"", &format!("\"{}\"", "é".repeat(32))).is_ok());
}

#[test]
fn a_detector_may_name_its_pack() {
    let m = Manifest::parse(GOOD).unwrap();
    assert_eq!(m.command("go").unwrap().pack_name("Demo"), "Demo (plugin)");
    let named = GOOD.replace("kind = \"detector\"", "kind = \"detector\"\npack = \"Found maps\"");
    assert_eq!(Manifest::parse(&named).unwrap().command("go").unwrap().pack_name("Demo"), "Found maps");
    let command = GOOD.replace("kind = \"detector\"", "kind = \"command\"\npack = \"Found maps\"");
    assert!(Manifest::parse(&command).unwrap_err().contains("only a detector"));
    let blank = GOOD.replace("kind = \"detector\"", "kind = \"detector\"\npack = \"  \"");
    assert!(Manifest::parse(&blank).unwrap_err().contains("pack name"));
}

#[test]
fn refuses_unknown_capabilities_and_paths() {
    let net = GOOD.replace("\"log\"]", "\"net.connect\"]");
    assert!(Manifest::parse(&net).unwrap_err().contains("no capability \"net.connect\""));
    let path = GOOD.replace("demo.wasm", "../host.wasm");
    assert!(Manifest::parse(&path).is_err());
    let id = GOOD.replace("id = \"demo\"", "id = \"../x\"");
    assert!(Manifest::parse(&id).is_err());
}

const WITH_SERVICES: &str = r#"
id = "svc"
name = "Svc"
version = "1.0.0"
interface = 1
revision = 3
min_editor = "0.0.1"
wasm = "svc.wasm"
capabilities = ["image.read", "input.read"]

[[services]]
id = "sum"
kind = "checksum"
title = "Sum"
variants = ["EDC16"]
covers = "everything"
storage_bytes = 2
needs_original = true
corrects = true

[[services]]
id = "hex"
kind = "file-convert"
title = "Hex"
extensions = ["hex", "s19"]
contract = 1

[[services]]
id = "who"
kind = "identify"
title = "Who"
"#;

fn with(text: &str, from: &str, to: &str) -> Result<Manifest, String> {
    Manifest::parse(&text.replace(from, to))
}

#[test]
fn services_parse_and_a_plugin_may_have_no_commands() {
    let m = Manifest::parse(WITH_SERVICES).unwrap();
    assert!(m.commands.is_empty());
    assert_eq!(m.services.len(), 3);
    let sum = m.service("sum").unwrap();
    assert_eq!(
        (sum.kind(), sum.storage_bytes, sum.needs_original, sum.corrects, sum.needs()),
        (ServiceKind::Checksum, Some(2), true, true, Capability::ImageRead)
    );
    assert_eq!(m.service("hex").unwrap().needs(), Capability::InputRead);
    assert_eq!((m.revision, m.min_editor.as_deref(), m.required_revision()), (Some(3), Some("0.0.1"), 3));
    // Nothing at all is refused.
    let nothing = "id = \"x\"\nname = \"X\"\nversion = \"1\"\ninterface = 1\nwasm = \"x.wasm\"\n";
    assert!(Manifest::parse(nothing).unwrap_err().contains("no [[commands]] and no [[services]]"));
}

#[test]
fn an_unknown_service_kind_says_a_newer_editor_may_be_needed() {
    let e = with(WITH_SERVICES, "kind = \"identify\"", "kind = \"ecu-flash\"").unwrap_err();
    assert!(e.contains("\"ecu-flash\"") && e.contains("newer LlandowEditor may be needed"), "{e}");
    let e = with(WITH_SERVICES, "kind = \"identify\"", "kind = \"detect\"").unwrap_err();
    assert!(e.contains("[[commands]] entry of kind"), "{e}");
}

#[test]
fn service_ids_are_unique_and_do_not_collide_with_command_ids() {
    let e = with(WITH_SERVICES, "id = \"who\"", "id = \"sum\"").unwrap_err();
    assert!(e.contains("\"sum\"") && e.contains("used twice"), "{e}");
    let with_command = format!("{WITH_SERVICES}\n[[commands]]\nid = \"sum\"\ntitle = \"Go\"\n");
    assert!(Manifest::parse(&with_command).unwrap_err().contains("used twice"));
    assert!(with(WITH_SERVICES, "id = \"who\"", "id = \"../x\"").is_err());
}

#[test]
fn converter_extensions_and_checksum_fields_are_checked() {
    for bad in ["[\"HEX\"]", "[\".hex\"]", "[]", "[\"\"]", "[\"a-b\"]", "[\"averyveryverylongextension\"]"] {
        let e = with(WITH_SERVICES, "extensions = [\"hex\", \"s19\"]", &format!("extensions = {bad}")).unwrap_err();
        assert!(e.contains("extension"), "{bad}: {e}");
    }
    let many = (0..17).map(|i| format!("\"e{i}\"")).collect::<Vec<_>>().join(", ");
    assert!(
        with(WITH_SERVICES, "extensions = [\"hex\", \"s19\"]", &format!("extensions = [{many}]"))
            .unwrap_err()
            .contains("1 to 16 extensions")
    );
    for bad in ["0", "65"] {
        assert!(
            with(WITH_SERVICES, "storage_bytes = 2", &format!("storage_bytes = {bad}")).unwrap_err().contains("storage_bytes"),
            "{bad}"
        );
    }
    assert!(with(WITH_SERVICES, "storage_bytes = 2\n", "").unwrap_err().contains("storage_bytes"));
    // Extensions on a checksum, or checksum fields on a converter, make no sense.
    assert!(with(WITH_SERVICES, "storage_bytes = 2", "storage_bytes = 2\nextensions = [\"x\"]").unwrap_err().contains("only a converter"));
    assert!(
        with(WITH_SERVICES, "extensions = [\"hex\", \"s19\"]", "extensions = [\"hex\"]\ncorrects = true")
            .unwrap_err()
            .contains("belong to a checksum")
    );
    // A service needs the capability its kind cannot work without.
    let e = with(WITH_SERVICES, "capabilities = [\"image.read\", \"input.read\"]", "capabilities = [\"image.read\"]").unwrap_err();
    assert!(e.contains("\"input.read\"") && e.contains("add it to capabilities"), "{e}");
    // Unknown fields stay refused.
    assert!(with(WITH_SERVICES, "title = \"Who\"", "title = \"Who\"\nsurprise = 1").is_err());
    assert!(with(WITH_SERVICES, "contract = 1", "contract = 0").unwrap_err().contains("contract starts at 1"));
    assert!(with(WITH_SERVICES, "min_editor = \"0.0.1\"", "min_editor = \"new\"").unwrap_err().contains("min_editor"));
}

#[test]
fn an_old_manifest_needs_revision_one_and_services_imply_three() {
    let m = Manifest::parse(GOOD).unwrap();
    assert_eq!((m.revision, m.required_revision()), (None, 1));
    let implied = with(WITH_SERVICES, "revision = 3\n", "").unwrap();
    assert_eq!(implied.required_revision(), 3, "services need revision 3 whether or not it is said");
}

const REV4: &str = r#"
id = "net-demo"
name = "Net demo"
version = "1.0.0"
interface = 1
wasm = "net_demo.wasm"
capabilities = ["net", "log", "install.serial", "machine.id"]
hosts = ["api.example.com", "login.example.com"]

[account]
title = "Example Tuning account"
mode = "form"
status = true
fields = [{ id = "user", label = "E-mail" }, { id = "password", label = "Password", secret = true }]

[[settings]]
id = "region"
label = "Region"
kind = "choice"
choices = ["eu", "us"]
default = "eu"
required = true

[[settings]]
id = "token"
label = "Token"
kind = "secret"

[[commands]]
id = "go"
title = "Go"
"#;

#[test]
fn revision_4_parses_and_implies_revision_4() {
    let m = Manifest::parse(REV4).unwrap();
    assert_eq!(m.hosts, vec!["api.example.com", "login.example.com"]);
    assert_eq!(m.settings.len(), 2);
    assert_eq!((m.settings[0].kind, m.settings[0].required, m.settings[1].kind), (SettingKind::Choice, true, SettingKind::Secret));
    let a = m.account.as_ref().unwrap();
    assert_eq!((a.mode, a.fields.len(), a.status, a.fields[1].secret), (AccountMode::Form, 2, true, true));
    assert_eq!(m.required_revision(), 4);
    assert_eq!(m.account_title(), Some("Example Tuning account"));
    assert!(
        m.requested().contains(&Capability::Net)
            && m.requested().contains(&Capability::InstallSerial)
            && m.requested().contains(&Capability::MachineId)
    );
    // A manifest that only has a setting, or only an install capability, also needs revision 4.
    let only_setting = with(GOOD, "[[commands]]", "[[settings]]\nid = \"a\"\nlabel = \"A\"\n\n[[commands]]").unwrap();
    assert_eq!(only_setting.required_revision(), 4);
    let only_serial = with(GOOD, "\"log\"]", "\"log\", \"install.serial\"]").unwrap();
    assert_eq!(only_serial.required_revision(), 4);
    // Revision 4 said out loud, and nothing implied, still needs 4.
    assert_eq!(with(GOOD, "interface = 1", "interface = 1\nrevision = 4").unwrap().required_revision(), 4);
}

#[test]
fn net_and_hosts_go_together() {
    let e = with(REV4, "hosts = [\"api.example.com\", \"login.example.com\"]\n", "").unwrap_err();
    assert!(e.contains("\"net\" is asked for but no hosts"), "{e}");
    let e = with(GOOD, "capabilities = [\"image.read\", \"log\"]", "capabilities = [\"log\"]\nhosts = [\"api.example.com\"]").unwrap_err();
    assert!(e.contains("hosts are listed but \"net\" is not"), "{e}");
    let many: Vec<String> = (0..9).map(|i| format!("\"h{i}.example.com\"")).collect();
    let e = with(REV4, "hosts = [\"api.example.com\", \"login.example.com\"]", &format!("hosts = [{}]", many.join(", "))).unwrap_err();
    assert!(e.contains("at most 8 hosts"), "{e}");
    let eight: Vec<String> = (0..8).map(|i| format!("\"h{i}.example.com\"")).collect();
    assert!(with(REV4, "hosts = [\"api.example.com\", \"login.example.com\"]", &format!("hosts = [{}]", eight.join(", "))).is_ok());
    let e = with(REV4, "\"login.example.com\"", "\"api.example.com\"").unwrap_err();
    assert!(e.contains("listed twice"), "{e}");
}

#[test]
fn only_exact_lower_case_ascii_dns_names_are_hosts() {
    for ok in ["api.example.com", "a.b", "xn--bcher-kva.example", "my-host.example.co.uk", "a1.example.com"] {
        assert!(check_host(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "localhost",
        "api",
        "*.example.com",
        "API.example.com",
        "127.0.0.1",
        "10.0.0.1",
        "1.2.3.4",
        "::1",
        "[::1]",
        "user@api.example.com",
        "api.example.com:443",
        "api.example.com/path",
        "https://api.example.com",
        "b\u{fc}cher.example",
        "api.example.com.",
        ".example.com",
        "a..b",
        "-a.example.com",
        "a-.example.com",
        "a b.example.com",
        "printer.local",
        "x.localhost",
        "api_x.example.com",
    ] {
        assert!(check_host(bad).is_err(), "{bad:?} should be refused");
    }
    assert!(check_host(&format!("{}.com", "a".repeat(64))).is_err());
    // Through the manifest.
    let e = with(REV4, "\"login.example.com\"", "\"*.example.com\"").unwrap_err();
    assert!(e.contains("wildcard"), "{e}");
}

#[test]
fn settings_are_checked() {
    let base = |extra: &str| with(REV4, "[[commands]]", &format!("[[settings]]\nid = \"x\"\nlabel = \"X\"\n{extra}\n[[commands]]"));
    assert!(base("").is_ok());
    assert!(base("kind = \"choice\"").unwrap_err().contains("needs 1 to 64 choices"));
    assert!(base("choices = [\"a\"]").unwrap_err().contains("only a choice has choices"));
    assert!(base("kind = \"secret\"\ndefault = \"x\"").unwrap_err().contains("cannot have a default"));
    assert!(base("kind = \"choice\"\nchoices = [\"a\"]\ndefault = \"b\"").unwrap_err().contains("not one of the choices"));
    assert!(base("kind = \"other\"").is_err(), "an unknown kind is refused");
    assert!(base("surprise = 1").is_err());
    let e = with(REV4, "id = \"token\"", "id = \"region\"").unwrap_err();
    assert!(e.contains("used twice"), "{e}");
    assert!(with(REV4, "id = \"token\"", "id = \"../t\"").is_err());
    let long = "x".repeat(4097);
    assert!(base(&format!("default = \"{long}\"")).unwrap_err().contains("4096 bytes"));
    // 32 are allowed, 33 are not.
    let many = |n: usize| (0..n).map(|i| format!("[[settings]]\nid = \"s{i}\"\nlabel = \"S\"\n")).collect::<String>();
    assert!(with(GOOD, "[[commands]]", &format!("{}[[commands]]", many(32))).is_ok());
    assert!(with(GOOD, "[[commands]]", &format!("{}[[commands]]", many(33))).unwrap_err().contains("at most 32"));
    // Values: length and choices.
    let m = Manifest::parse(REV4).unwrap();
    assert!(m.settings[0].check("eu").is_ok() && m.settings[0].check("").is_ok());
    assert!(m.settings[0].check("asia").is_err());
    assert!(m.settings[1].check(&"x".repeat(4096)).is_ok());
    assert!(m.settings[1].check(&"x".repeat(4097)).is_err());
    assert!(m.settings[1].check("a\0b").is_err());
}

#[test]
fn standalone_delivery_needs_an_account_net_and_revision_six() {
    let signin = REV4.split("[[commands]]").next().unwrap();
    assert!(Manifest::parse(signin).is_err());
    let supplier = signin.replace("status = true", "delivery = true");
    let m = Manifest::parse(&supplier).unwrap();
    assert_eq!(m.required_revision(), 6);
    assert!(m.account.unwrap().delivery);
    assert!(m.commands.is_empty() && m.services.is_empty());
    assert!(!Manifest::parse(REV4).unwrap().account.unwrap().delivery);
    assert!(with(&supplier, "\"net\", ", "").is_err());
    assert!(with(&supplier, "delivery = true", "delivery = false").is_err());
    assert!(with(GOOD, "[[commands]]", "delivery = true\n[[commands]]").is_err());
}

#[test]
fn a_managed_connection_only_names_the_editor_connection_it_represents() {
    let text = r#"
id = "example"
name = "extension Example"
version = "1"
interface = 1
wasm = "empty.wasm"
connection = "example"
"#;
    let m = Manifest::parse(text).unwrap();
    assert_eq!(m.connection.as_deref(), Some("example"));
    assert_eq!(m.required_revision(), 6);
    assert_eq!(Manifest::parse(&toml::to_string(&m).unwrap()).unwrap(), m);
    assert!(with(text, "connection = \"example\"", "connection = \"other\"").is_err());
    for name in ["extension", "extension  ", "Example", "Extension Example", "extension Hidden\\nText"] {
        assert!(with(text, "extension Example", name).is_err());
    }
    for extra in [
        "hosts = [\"example.com\"]",
        "capabilities = [\"log\"]",
        "[[commands]]\nid = \"go\"\ntitle = \"Go\"",
        "[[services]]\nid = \"s\"\nkind = \"identify\"\ntitle = \"S\"",
        "[[settings]]\nid = \"s\"\nlabel = \"S\"",
        "[account]\ntitle = \"A\"\nmode = \"browser\"",
        "[ribbon]\ntitle = \"R\"\ngroups = []",
    ] {
        assert!(Manifest::parse(&format!("{text}{extra}")).unwrap_err().contains("connection"), "{extra}");
    }
}

#[test]
fn the_account_table_is_checked() {
    let e = with(
        REV4,
        "capabilities = [\"net\", \"log\", \"install.serial\", \"machine.id\"]\nhosts = [\"api.example.com\", \"login.example.com\"]",
        "capabilities = [\"log\"]",
    )
    .unwrap_err();
    assert!(e.contains("[account] needs the \"net\" capability"), "{e}");
    assert!(with(REV4, "mode = \"form\"", "mode = \"browser\"").unwrap_err().contains("browser sign-in has no fields"));
    let browser = with(REV4, "mode = \"form\"", "mode = \"browser\"\n").unwrap_err();
    assert!(browser.contains("no fields"));
    let ok = REV4
        .replace("mode = \"form\"", "mode = \"browser\"")
        .replace("fields = [{ id = \"user\", label = \"E-mail\" }, { id = \"password\", label = \"Password\", secret = true }]\n", "");
    assert!(Manifest::parse(&ok).is_ok());
    let none =
        REV4.replace("fields = [{ id = \"user\", label = \"E-mail\" }, { id = \"password\", label = \"Password\", secret = true }]\n", "");
    assert!(Manifest::parse(&none).unwrap_err().contains("1 to 4 fields"));
    let five = (0..5).map(|i| format!("{{ id = \"f{i}\", label = \"F\" }}")).collect::<Vec<_>>().join(", ");
    let e = with(
        REV4,
        "fields = [{ id = \"user\", label = \"E-mail\" }, { id = \"password\", label = \"Password\", secret = true }]",
        &format!("fields = [{five}]"),
    )
    .unwrap_err();
    assert!(e.contains("1 to 4 fields"), "{e}");
    assert!(with(REV4, "id = \"password\"", "id = \"user\"").unwrap_err().contains("used twice"));
    assert!(with(REV4, "mode = \"form\"", "mode = \"popup\"").is_err());
    assert!(with(REV4, "title = \"Example Tuning account\"", "title = \" \"").unwrap_err().contains("title"));
    assert!(with(REV4, "status = true", "status = true\nextra = 1").is_err());
}

#[test]
fn the_reserved_account_id_cannot_be_a_plugins_own() {
    assert!(!is_safe_id(ACCOUNT_SERVICE_ID));
    let e = with(GOOD, "id = \"go\"", "id = \"$account\"").unwrap_err();
    assert!(e.contains("$account"), "{e}");
    let svc = format!("{WITH_SERVICES}\n");
    assert!(with(&svc, "id = \"who\"", "id = \"$account\"").is_err());
}

#[test]
fn an_unknown_capability_lists_the_real_ones() {
    let e = with(GOOD, "\"log\"]", "\"files\"]").unwrap_err();
    assert!(e.contains("\"files\"") && e.contains("net") && e.contains("machine.id") && !e.contains("no file, network or gateway"), "{e}");
}

#[test]
fn a_manifest_with_thousands_of_services_and_capabilities_is_read_at_once() {
    let many = format!("\"input.read\", {}\"image.read\"", "\"log\", ".repeat(40_000));
    let mut text = WITH_SERVICES.replace(r#""image.read", "input.read""#, &many);
    for i in 0..3_000 {
        text.push_str(&format!("\n[[services]]\nid = \"s{i}\"\nkind = \"identify\"\ntitle = \"S\"\n"));
    }
    let started = std::time::Instant::now();
    assert_eq!(Manifest::parse(&text).unwrap().services.len(), 3_003);
    // Under half a megabyte of text; reading it must not freeze the plugin list.
    assert!(started.elapsed() < std::time::Duration::from_secs(3), "{:?}", started.elapsed());
}
