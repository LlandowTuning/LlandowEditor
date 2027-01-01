use std::io::{Read, Write};

use super::*;

fn manual(address: &str) -> ProxySetting {
    ProxySetting { mode: Mode::Manual, address: address.into() }
}

/// A made-up user name and password as they stand in an address, put together here so that no
/// source line holds an address with a sign-in.
const SIGN_IN: &str = "me:secret@";

fn via(host: &str, port: u16) -> Route {
    Route::Via(Address { host: host.into(), port })
}

#[test]
fn an_address_with_a_sign_in_or_of_another_kind_is_refused_with_the_reason() {
    assert_eq!(parse(" http://Proxy.example:8080/ ").unwrap().to_string(), "http://proxy.example:8080");
    assert_eq!(parse("10.0.0.1:3128").unwrap().to_string(), "http://10.0.0.1:3128");
    for with_sign_in in [format!("http://{SIGN_IN}proxy:8080"), format!("{SIGN_IN}proxy:8080"), "http://me@proxy:8080".to_string()] {
        let why = parse(&with_sign_in).unwrap_err();
        assert!(why.contains("user name or password"), "{why}");
        assert!(!why.contains("secret"), "{why}");
    }
    assert!(parse("https://proxy:8080").unwrap_err().contains("HTTPS is not supported"));
    for socks in ["socks5://proxy:1080", "socks://proxy:1080", "SOCKS4://proxy:1080"] {
        assert!(parse(socks).unwrap_err().contains("SOCKS proxies are not supported"), "{socks}");
    }
    assert!(parse("ftp://proxy:21").unwrap_err().contains("“ftp://” is not a kind of proxy"));
    assert!(parse("http://proxy").unwrap_err().contains("port"));
    assert!(parse("http://proxy:0").unwrap_err().contains("1 to 65535"));
    assert!(parse("http://proxy:8080/path").unwrap_err().contains("only the proxy's name and port"));
    assert!(parse("http://[::1]:8080").unwrap_err().contains("IPv6"));
    assert!(parse("").is_err());

    // A password written into the settings file by hand does not stay there, and the choice does not travel.
    let mut settings = crate::app::settings::Settings::from_bytes(
        format!(r#"{{"schemaVersion":1,"proxy":{{"mode":"manual","address":"http://{SIGN_IN}proxy:8080"}}}}"#).as_bytes(),
    );
    assert_eq!(settings.proxy, manual(""));
    settings.proxy = manual("http://proxy.example:8080");
    let exported = String::from_utf8(crate::app::settings::transfer::export(&settings).unwrap()).unwrap();
    assert!(!exported.contains("proxy"), "{exported}");
}

#[test]
fn each_choice_routes_a_request_as_it_says() {
    const SITE: &str = "llandoweditor.tuning.wales";
    let none = |_: &str| None;
    let windows = Internet { enabled: true, server: "winproxy:8080".into(), bypass: "<local>;*.intranet.example".into(), script: false };

    // No proxy: whatever the system says.
    let direct = ProxySetting { mode: Mode::None, address: "http://proxy:1".into() };
    let variable = |name: &str| (name == "HTTPS_PROXY").then(|| "http://envproxy:3128".to_string());
    assert_eq!(plan(&direct, SITE, &variable, Some(&windows)).route, Route::Direct);

    // This proxy: the address, whatever the system says. One that cannot be used stops the request.
    assert_eq!(plan(&manual("http://proxy:8080"), SITE, &variable, Some(&windows)).route, via("proxy", 8080));
    assert!(matches!(plan(&manual(""), SITE, &none, None).route, Route::Blocked(_)));
    assert!(matches!(plan(&manual("socks5://proxy:1080"), SITE, &none, None).route, Route::Blocked(why) if why.contains("SOCKS")));

    // The system setting: the variable first, with its exceptions, then Windows.
    let system = ProxySetting::default();
    assert_eq!(system.mode, Mode::System);
    assert_eq!(plan(&system, SITE, &none, None).route, Route::Direct);
    assert_eq!(plan(&system, SITE, &variable, Some(&windows)).route, via("envproxy", 3128));
    let excepted = |name: &str| match name {
        "HTTPS_PROXY" => Some("http://envproxy:3128".to_string()),
        "NO_PROXY" => Some("localhost, .tuning.wales".to_string()),
        _ => None,
    };
    assert_eq!(plan(&system, SITE, &excepted, None).route, Route::Direct);
    assert_eq!(plan(&system, "example.org", &excepted, None).route, via("envproxy", 3128));
    // A sign-in in the variable is left out, and a kind that cannot be used leaves the request direct.
    let signed = |name: &str| (name == "https_proxy").then(|| format!("http://{SIGN_IN}envproxy:3128"));
    let with = plan(&system, SITE, &signed, None);
    assert_eq!(with.route, via("envproxy", 3128));
    assert!(with.why.contains("without the user name and password") && !with.why.contains("secret"), "{}", with.why);
    let socks = |name: &str| (name == "ALL_PROXY").then(|| "socks5://envproxy:1080".to_string());
    let unusable = plan(&system, SITE, &socks, None);
    assert_eq!(unusable.route, Route::Direct);
    assert!(unusable.why.contains("ALL_PROXY") && unusable.why.contains("SOCKS"), "{}", unusable.why);

    assert_eq!(plan(&system, SITE, &none, Some(&windows)).route, via("winproxy", 8080));
    assert_eq!(plan(&system, "files.intranet.example", &none, Some(&windows)).route, Route::Direct);
    assert_eq!(plan(&system, "fileserver", &none, Some(&windows)).route, Route::Direct);
    let off = Internet { enabled: false, script: true, ..windows.clone() };
    let script = plan(&system, SITE, &none, Some(&off));
    assert_eq!(script.route, Route::Direct);
    assert!(script.why.contains("setup script"), "{}", script.why);
    let listed = Internet { server: "http=a:80;https=http://b:8443;ftp=c:21".into(), ..windows.clone() };
    assert_eq!(plan(&system, SITE, &none, Some(&listed)).route, via("b", 8443));
    let no_https = Internet { server: "http=a:80;socks=c:1080".into(), ..windows };
    assert_eq!(plan(&system, SITE, &none, Some(&no_https)).route, Route::Direct);
}

#[test]
fn a_test_says_what_happened_in_plain_words() {
    let through = Plan::new(via("proxy", 8080), "The proxy set in Preferences is used.");
    let direct = Plan::new(Route::Direct, "No proxy is used, as chosen in Preferences.");
    let say = |tried: Tried, plan: &Plan| words(&tried, plan, "site.example");
    assert!(say(Tried::Answered(200), &through).starts_with("Reached site.example through the proxy http://proxy:8080."));
    assert!(say(Tried::Answered(200), &direct).starts_with("Reached site.example directly."));
    assert!(say(Tried::Answered(503), &direct).contains("unexpected status 503"));
    assert!(
        say(Tried::Failed(Failure::ProxyRefused), &through).starts_with("The proxy http://proxy:8080 refused to connect to site.example.")
    );
    assert!(say(Tried::Failed(Failure::ProxySignIn), &through).contains("needs a sign-in"));
    assert!(say(Tried::Failed(Failure::NameNotFound), &through).starts_with("The proxy's name was not found: proxy."));
    assert!(say(Tried::Failed(Failure::NameNotFound), &direct).starts_with("The name site.example was not found."));
    assert!(say(Tried::Failed(Failure::NotConnected), &through).starts_with("Could not connect to the proxy http://proxy:8080."));
    assert!(say(Tried::Failed(Failure::TimedOut), &direct).starts_with("Timed out: site.example did not answer in time."));
    assert!(say(Tried::Failed(Failure::TimedOut), &through).starts_with("Timed out: no answer came through the proxy"));
    assert!(say(Tried::Failed(Failure::NotTrusted), &through).contains("inspects HTTPS traffic"));
    assert!(say(Tried::Failed(Failure::Other), &direct).ends_with("No proxy is used, as chosen in Preferences."));
}

/// A proxy on this computer that answers one request to connect with `status` and hands back what it was sent.
fn local_proxy(status: &'static str) -> (u16, std::thread::JoinHandle<String>) {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let served = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut asked = Vec::new();
        let mut byte = [0];
        while !asked.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
            asked.push(byte[0]);
        }
        let _ = stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes());
        String::from_utf8_lossy(&asked).into_owned()
    });
    (port, served)
}

#[test]
fn the_chosen_proxy_is_asked_to_connect_and_its_refusals_are_told_apart() {
    // The site's name is never looked up: only the proxy on this computer is contacted.
    for (status, expected) in
        [("407 Proxy Authentication Required", "needs a sign-in"), ("403 Forbidden", "refused to connect to site.invalid")]
    {
        let (port, served) = local_proxy(status);
        let said = test(&manual(&format!("http://127.0.0.1:{port}")), "https://site.invalid/updates/latest.json");
        assert!(said.contains(expected), "{said}");
        let asked = served.join().unwrap();
        assert!(asked.starts_with("CONNECT site.invalid:443 HTTP/1.1\r\n"), "{asked}");
        assert!(!asked.to_ascii_lowercase().contains("authorization"), "{asked}");
    }
    // A proxy of the user's own that cannot be used sends nothing.
    assert!(test(&manual(""), "https://site.invalid/updates/latest.json").starts_with("Nothing was sent."));
}

#[test]
fn the_network_group_changes_the_choice_and_keeps_only_an_address_it_accepts() {
    use egui_kittest::kittest::Queryable;
    let mut h = egui_kittest::Harness::builder().with_size([700.0, 400.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (network, setting, changed): &mut (ui::Network, ProxySetting, bool)| {
            *changed |= network.show(ui, setting, "https://site.invalid/updates/latest.json");
        },
        Default::default(),
    );
    h.run_steps(2);
    assert!(!h.state().2);
    h.get_by_label("No proxy").click();
    h.run_steps(2);
    assert_eq!(h.state().1.mode, Mode::None);
    assert!(h.state().2);
    // Typing an address chooses "This proxy". One with a password is shown as refused and not kept.
    h.get_by_role(eframe::egui::accesskit::Role::TextInput).focus();
    h.run_steps(2);
    h.get_by_role(eframe::egui::accesskit::Role::TextInput).type_text(&format!("http://{SIGN_IN}proxy:8080"));
    h.run_steps(2);
    assert_eq!(h.state().1, manual(""));
    h.get_by_label_contains("does not keep or send a proxy sign-in");
}
