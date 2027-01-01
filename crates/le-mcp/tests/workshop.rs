//! Both clients use the packaged stdio bridge, authenticated loopback server
//! and production command session. The synthetic image never leaves this process.
use le_command::{Entry, Outcome, Session, Workspace};
use le_core::{
    DataMode, Image,
    edit::History,
    maps::{AxisSource, DetectionEvidence, MapDef, Origin},
};
use le_mcp::Server;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn workspace<'a>(image: &'a Image, maps: &'a [Entry]) -> Workspace<'a> {
    Workspace { history: None, project: "Synthetic workshop", version: "v1", element: "demo", image, maps, writable: true, selection: None }
}

fn workshop(interactive: bool) {
    let mut data = vec![0xA5; 128];
    let mut entries = vec![];
    for (n, bank) in ["B", "A", "unknown"].into_iter().enumerate() {
        let mut map = MapDef::new("Bench correction", "demo", 8 + 32 * n as u64, 5, 1, DataMode::U16HiLo);
        map.x_axis.name = "Bench speed".into();
        map.x_axis.unit = "rpm".into();
        map.x_axis.source = AxisSource::Fixed { values: vec![2000., 2250., 2500., 2750., 3000.] };
        map.factor = 0.5;
        map.unit = "kPa".into();
        map.mirror_x = true;
        map.cell_stride = 1;
        map.symbol = format!("BENCH_{bank}");
        map.potential = n == 2;
        map.evidence = Some(DetectionEvidence {
            detector: "Synthetic test".into(),
            method: if n == 2 { "structural" } else { "exact-binary" }.into(),
            bank: Some(bank.into()),
            role: Some("correction".into()),
            ..Default::default()
        });
        for (i, v) in [20, 20, 60, 20, 20].into_iter().enumerate() {
            let at = map.cell_offset(0, i);
            map.storage.encode(v, &mut data[at..at + 2]);
        }
        entries.push(Entry { pack: "bench".into(), pack_name: "Workshop".into(), origin: Origin::Scan, map });
    }
    let source = format!("{:x}", Sha256::digest(&data));
    for entry in &mut entries {
        entry.map.evidence.as_mut().unwrap().source_sha256 = source.clone();
    }
    let mut expected = data.clone();
    let target = &entries[1].map;
    for (i, v) in [20, 25, 68, 25, 20].into_iter().enumerate() {
        let at = target.cell_offset(0, i);
        target.storage.encode(v, &mut expected[at..at + 2]);
    }
    let mut image = Image::new(data.clone());
    let mut session = Session::default();
    let mut history = History::default();
    let host = thread::current();
    let server = Server::start(move || host.unpark()).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_llandoweditor-mcp"));
    cmd.env("LE_MCP_PORT", server.port().to_string()).env("LE_MCP_TOKEN", server.token());
    if !interactive {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    }
    let mut child = cmd.spawn().unwrap();
    let client = if interactive {
        None
    } else {
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        Some(thread::spawn(move || {
            let mut id = 0;
            let mut rpc = |method: &str, params: Value| {
                id += 1;
                writeln!(input, "{}", json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})).unwrap();
                let mut s = String::new();
                output.read_line(&mut s).unwrap();
                let reply: Value = serde_json::from_str(&s).unwrap();
                assert_eq!(reply["id"], id);
                assert!(reply.get("error").is_none(), "{reply}");
                reply["result"].clone()
            };
            assert_eq!(
                rpc("initialize", json!({"protocolVersion":"2025-06-18","clientInfo":{"name":"test","version":"1"},"capabilities":{}}))["serverInfo"]
                    ["name"],
                "llandoweditor"
            );
            let tools = rpc("tools/list", json!({}));
            let names: Vec<_> = tools["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
            assert_eq!(names, ["context", "view", "preview", "changeset", "apply"]);
            let mut call = |name: &str, args: Value| {
                let response = rpc("tools/call", json!({"name":name,"arguments":args}));
                assert_eq!(response["isError"], false, "{response}");
                response["structuredContent"].clone()
            };
            let c = call("context", json!({}));
            assert_eq!(c["maps"][1]["detection"]["sourceMatches"], "both");
            let target = c["maps"].as_array().unwrap().iter().find(|m| m["detection"]["bank"] == "A").unwrap()["handle"].clone();
            let info = call("view", json!({"context":c["context"],"map":target}));
            assert_eq!(info["unit"], "kPa");
            let preview = call(
                "preview",
                json!({"context":c["context"],"map":target,"steps":[
                    {"op":"add","x":{"min":2250,"max":2750,"unit":"rpm"},"value":2,"unit":"kPa"},
                    {"op":"add","cell":[0,2],"value":4,"unit":"kPa"},
                    {"op":"smooth","columns":[0,4],"reference":"original","along":"x"}
                ]}),
            );
            assert_eq!(preview["changedCells"], 3);
            assert_eq!(preview["maps"][0]["bank"], "A");
            assert_eq!(preview["maps"][0]["symbol"], "BENCH_A");
            assert_eq!(preview["maps"][0]["changedBreakpoints"], 0);
            let token = json!({"token":preview["token"]});
            let review = call("changeset", token.clone());
            assert_eq!(review["approved"], true);
            let saved = call("apply", token.clone());
            assert_eq!(saved["sha256"], review["sha256"]);
            assert_eq!(call("apply", token)["replayed"], true);
            let diff = call("view", json!({"context":saved["context"],"map":target,"detail":"changed"}));
            assert_eq!(diff["cells"][1]["current"], 34.0);
        }))
    };
    let mut committed = 0;
    let mut verified = false;
    let start = Instant::now();
    loop {
        if let Some(call) = server.next_call() {
            let ws = workspace(&image, &entries);
            let result = session.call(&ws, &call.tool, &call.arguments).map(|out| match out {
                Outcome::Reply(result) => {
                    if committed == 1
                        && call.tool == "view"
                        && call.arguments["map"] == "m2"
                        && matches!(call.arguments["detail"].as_str(), Some("grid" | "changed"))
                    {
                        verified = true;
                    }
                    // Test-only stand-in for the local review click, scoped to this one exact result.
                    if call.tool == "preview"
                        && result["token"].is_string()
                        && result["sha256"] == format!("{:x}", Sha256::digest(&expected))
                    {
                        assert!(session.approve(result["token"].as_str().unwrap()));
                    }
                    result
                }
                Outcome::Commit { proposal, mut receipt } => {
                    history.apply(&mut image, proposal);
                    assert_eq!(image.data(), expected.as_slice());
                    assert_eq!(receipt["sha256"], format!("{:x}", Sha256::digest(image.data())));
                    committed += 1;
                    session.committed(&workspace(&image, &entries), &mut receipt);
                    receipt
                }
            });
            if interactive {
                eprintln!("Workshop tool {} · {}", call.tool, if result.is_ok() { "ok" } else { "refused" });
            }
            call.respond(result);
        }
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if (interactive && verified) || start.elapsed() > Duration::from_secs(if interactive { 600 } else { 30 }) {
            thread::sleep(Duration::from_millis(400));
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        thread::park_timeout(Duration::from_millis(15));
    }
    if let Some(client) = client {
        client.join().unwrap();
    }
    assert_eq!(committed, 1);
    assert!(verified);
    assert_eq!(image.data(), expected.as_slice());
    history.undo(&mut image);
    assert_eq!(image.data(), data.as_slice());
    assert!(!history.can_undo());
}

#[test]
fn mcp_only_workshop() {
    workshop(false)
}

#[test]
#[ignore = "Interactive MCP client on stdin. Run with --ignored --nocapture."]
fn interactive_workshop() {
    workshop(true)
}
