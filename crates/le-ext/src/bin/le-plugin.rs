//! Author and test local WebAssembly plugins. Only "build" invokes Cargo.
//! Only "test" executes a plugin, with temporary local capabilities.

#[path = "le-plugin/fixture.rs"]
mod fixture;

use std::env;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;

use le_core::project::fsio;
use le_ext::{Host, Limits, Loaded, compat, manifest, package, trust};

/// The editor a plugin's compatibility note is checked against: the release
/// number when the build was given one, else the workspace's.
const EDITOR_VERSION: &str = match option_env!("LLANDOW_EDITOR_VERSION") {
    Some(release) => release,
    None => env!("CARGO_PKG_VERSION"),
};

const HELP: &str = "\
le-plugin — local LlandowEditor WebAssembly plugins

  new DIR [--id ID] [--sdk-path DIR]   Create a standalone Rust plugin
  build DIR                            Build trusted Rust source and check its .wasm
  check SOURCE                         Validate without executing (alias: validate)
  inspect SOURCE                       Show manifest, compatibility and grant hash
  pack DIR [--out FILE.ltplugin]       Package a built plugin without overwriting
  test SOURCE ENTRY FIXTURE [key=value ... | TARGET.bin]
                                       Run one command or service locally

SOURCE is a plugin folder or .ltplugin file. No editor grants are read or saved.
Local tests require all requested capabilities. Plugins requesting net, install.serial
or machine.id can be checked and packaged, but cannot run in an offline fixture.
Install the Rust target for build with rustup target add wasm32-unknown-unknown.";

fn main() -> ExitCode {
    match run(&env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("le-plugin: {}", e.escape_debug());
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let Some((action, args)) = args.split_first() else {
        println!("{HELP}");
        return Ok(());
    };
    if matches!(action.as_str(), "-h" | "--help" | "help") || args == ["--help"] {
        println!("{HELP}");
        return Ok(());
    }
    let Some((source, rest)) = args.split_first() else {
        return Err("Expected a path. See le-plugin --help.".into());
    };
    let path = Path::new(source);
    if matches!(action.as_str(), "new" | "scaffold") {
        return scaffold(path, rest);
    }
    let host = Arc::new(Host::new(Limits::default()));
    match (action.as_str(), rest) {
        ("build", []) => build(&host, path),
        ("pack", args) => {
            let destination = match args {
                [] => path.join(format!("{}.ltplugin", trust::folder_manifest(path)?.1.id)),
                [flag, file] if flag == "--out" || flag == "-o" => PathBuf::from(file),
                [file] => PathBuf::from(file),
                _ => return Err("Usage: le-plugin pack DIR [--out FILE.ltplugin]".into()),
            };
            if !package::is_package(&destination) {
                return Err("Output file must end in .ltplugin".into());
            }
            let bytes = package::pack(&host, path)?;
            let dir = destination.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
            temp.write_all(&bytes).and_then(|_| temp.as_file().sync_all()).map_err(|e| e.to_string())?;
            temp.persist_noclobber(&destination).map_err(|e| format!("Cannot create {}: {e}", destination.display()))?;
            println!("Packed {} bytes into {}", bytes.len(), destination.display());
            Ok(())
        }
        ("inspect" | "check" | "validate", []) => {
            let loaded = host.load(&trust::read_source(path))?;
            describe(&loaded);
            if action == "inspect" {
                println!("{}", serde_json::to_string_pretty(&loaded.manifest).map_err(|e| e.to_string())?);
            }
            Ok(())
        }
        ("test", [entry, fixture, params @ ..]) => {
            let loaded = host.load(&trust::read_source(path))?;
            fixture::test(&host, &loaded, entry, Path::new(fixture), params)
        }
        _ => Err("Unknown command or arguments. See le-plugin --help.".into()),
    }
}

fn describe(loaded: &Loaded) {
    let m = &loaded.manifest;
    println!(
        "{} {:?} • interface {} revision {} • {} commands, {} services",
        m.id,
        m.version,
        m.interface,
        m.required_revision(),
        m.commands.len(),
        m.services.len()
    );
    println!("Grant SHA-256  {}", loaded.hash);
    if let Some(note) = compat::editor_note(m, EDITOR_VERSION) {
        println!("{note}");
    }
    for service in &m.services {
        if let Err(why) = compat::service(m, service).runnable() {
            println!("Unavailable service  {}", why.escape_debug());
        }
    }
}

fn scaffold(dir: &Path, mut args: &[String]) -> Result<(), String> {
    let mut sdk = Path::new(env!("CARGO_MANIFEST_DIR")).join("../le-ext-sdk");
    let mut id = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
    while let [key, value, tail @ ..] = args {
        match key.as_str() {
            "--sdk-path" => sdk = PathBuf::from(value),
            "--id" => id = value,
            _ => return Err(format!("Unknown option {key}")),
        }
        args = tail;
    }
    if !args.is_empty() || !manifest::is_safe_id(id) {
        return Err("Use new DIR [--id ID] [--sdk-path DIR] with a valid plugin id.".into());
    }
    let sdk = sdk.canonicalize().map_err(|e| format!("Use --sdk-path to point to crates/le-ext-sdk ({e})"))?;
    if !sdk.join("Cargo.toml").is_file() {
        return Err("Expected the le-ext-sdk folder with Cargo.toml.".into());
    }
    let sdk_path = toml::Value::String(sdk.to_str().ok_or("The SDK path must be UTF-8.")?.into());
    let cargo = format!(
        r#"[package]
name = "plugin-{}"
version = "0.1.0"
edition = "2024"
publish = false

[workspace]

[lib]
name = "plugin"
crate-type = ["cdylib"]

[dependencies]
le-ext-sdk = {{ path = {sdk_path} }}
"#,
        id.replace('.', "-")
    );
    let manifest = format!(
        r#"id = "{id}"
name = "{id}"
version = "0.1.0"
interface = 1
wasm = "plugin.wasm"
capabilities = ["log"]

[[commands]]
id = "hello"
title = "Show file length"
"#
    );
    let source = r#"use le_ext_sdk::{Context, log, plugin};

fn run(ctx: &Context) -> Result<(), String> {
    log(&format!("The file contains {} bytes.", ctx.file_len));
    Ok(())
}

plugin!(run);
"#;
    fs::create_dir(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    fs::create_dir(dir.join("src")).map_err(|e| e.to_string())?;
    for (file, text) in [
        ("Cargo.toml", cargo.as_str()),
        ("plugin.toml", &manifest),
        ("src/lib.rs", source),
        (".gitignore", "/target/\n/*.wasm\n/*.ltplugin\n"),
    ] {
        fs::write(dir.join(file), text).map_err(|e| format!("{file}: {e}"))?;
    }
    println!("Created {id}. Next run le-plugin build {}", dir.display());
    Ok(())
}

fn build(host: &Host, dir: &Path) -> Result<(), String> {
    let (text, manifest) = trust::folder_manifest(dir)?;
    // Ask Cargo where it wrote the artifact. Workspace roots, custom lib
    // names and CARGO_TARGET_DIR need not follow a particular layout.
    let out = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(dir)
        .args([
            "build",
            "--manifest-path",
            "Cargo.toml",
            "--lib",
            "--release",
            "--target",
            "wasm32-unknown-unknown",
            "--message-format=json-render-diagnostics",
        ])
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("Cannot start Cargo: {e}"))?;
    if !out.status.success() {
        return Err("Build failed. Check the diagnostics and rustup target add wasm32-unknown-unknown.".into());
    }
    let mut artifacts = Vec::new();
    for line in out.stdout.split(|b| *b == b'\n') {
        if let Ok(msg) = serde_json::from_slice::<serde_json::Value>(line)
            && msg["reason"] == "compiler-artifact"
            && let Some(files) = msg["filenames"].as_array()
        {
            artifacts.extend(files.iter().filter_map(|f| f.as_str()).filter(|f| f.ends_with(".wasm")).map(PathBuf::from));
        }
    }
    let [artifact] = artifacts.as_slice() else {
        return Err("Expected a single .wasm artifact. Set [lib] crate-type = [\"cdylib\"].".into());
    };
    let wasm = fsio::read_bounded(artifact, trust::MAX_WASM_BYTES).map_err(|e| e.to_string())?;
    let destination = dir.join(&manifest.wasm);
    // A rebuild can update a previous binary, but should never replace a
    // link or a text source someone has saved under the declared name.
    match fs::symlink_metadata(&destination) {
        Ok(meta) => {
            let mut header = [0; 8];
            if !meta.is_file()
                || fs::File::open(&destination).and_then(|mut f| f.read_exact(&mut header)).is_err()
                || &header != b"\0asm\x01\0\0\0"
            {
                return Err(format!("Move {} aside before building. It is not a regular binary module.", destination.display()));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    let loaded = host.load_bytes(manifest, &trust::plugin_hash(&text, &wasm), &wasm)?;
    fsio::atomic_write(&destination, &wasm).map_err(|e| format!("{}: {e}", destination.display()))?;
    println!("Built {}", destination.display());
    describe(&loaded);
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn compatibility_is_checked_against_the_release_it_was_built_as() {
        assert_eq!(super::EDITOR_VERSION, option_env!("LLANDOW_EDITOR_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")));
    }
}
