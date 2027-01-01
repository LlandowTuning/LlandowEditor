//! Building and installing the example plugins kept in this repository
//! (le-ext-sdk's examples), for tests and for plugin authors working here. Needs the source tree and the
//! `wasm32-unknown-unknown` target (`rustup target add wasm32-unknown-unknown`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The example plugins: folder under `crates/le-ext-sdk/examples`, and the
/// `.wasm` it builds.
pub const EXAMPLES: [(&str, &str); 9] = [
    ("ff-runs", "ff_runs.wasm"),
    ("map-percent", "map_percent.wasm"),
    ("sum16-checksum", "sum16_checksum.wasm"),
    ("hexdump-import", "hexdump_import.wasm"),
    ("byte-tools", "byte_tools.wasm"),
    ("tuner-account", "tuner_account.wasm"),
    ("account-demo", "account_demo.wasm"),
    ("reversed-rows", "reversed_rows.wasm"),
    ("map-finder", "map_finder.wasm"),
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn examples_source() -> PathBuf {
    repo().join("crates/le-ext-sdk/examples")
}

/// Where a plugin's sources are, and the cargo workspace that builds it.
fn source_of(folder: &str) -> Option<(PathBuf, PathBuf)> {
    EXAMPLES.iter().any(|(f, _)| *f == folder).then(|| (examples_source().join(folder), examples_source()))
}

/// Build one cargo workspace for wasm32, once per process, into
/// `<name>` beside the running program's folder (in a test, the cargo
/// profile folder). Returns the folder holding the `.wasm` files.
fn build_workspace(workspace: &Path, name: &str) -> Result<PathBuf, String> {
    static BUILT: OnceLock<Mutex<HashMap<PathBuf, Result<PathBuf, String>>>> = OnceLock::new();
    let mut built = BUILT.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(r) = built.get(workspace) {
        return r.clone();
    }
    let result = (|| {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let base = exe.parent().and_then(Path::parent).ok_or("no folder for the build")?;
        let target = base.join(name);
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let out = std::process::Command::new(cargo)
            .args(["build", "--quiet", "--release", "--target", "wasm32-unknown-unknown", "--manifest-path"])
            .arg(workspace.join("Cargo.toml"))
            .arg("--target-dir")
            .arg(&target)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("CARGO_BUILD_TARGET")
            .output()
            .map_err(|e| format!("could not run cargo: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "building the plugins in {} failed. Is the target installed? rustup target add wasm32-unknown-unknown\n{}",
                workspace.display(),
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(target.join("wasm32-unknown-unknown").join("release"))
    })();
    built.insert(workspace.to_path_buf(), result.clone());
    result
}

/// Build the examples. Returns the folder holding their `.wasm` files.
pub fn build() -> Result<PathBuf, String> {
    build_workspace(&examples_source(), "example-plugins")
}

/// Build the named plugins (folder names from [`EXAMPLES`]) and install them into `plugins`, each in its own folder
/// with its `plugin.toml`.
pub fn install(plugins: &Path, which: &[&str]) -> Result<(), String> {
    for folder in which {
        let (dir, workspace) = source_of(folder).ok_or_else(|| format!("there is no plugin \"{folder}\" in this repository"))?;
        let wasm = EXAMPLES.iter().find(|(f, _)| f == folder).map(|(_, w)| *w).expect("listed");
        let name = if workspace == examples_source() { "example-plugins".to_string() } else { format!("plugin-{folder}") };
        let built = build_workspace(&workspace, &name)?;
        let to = plugins.join(folder);
        std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
        std::fs::copy(dir.join("plugin.toml"), to.join("plugin.toml")).map_err(|e| format!("plugin.toml: {e}"))?;
        std::fs::copy(built.join(wasm), to.join(wasm)).map_err(|e| format!("{wasm}: {e}"))?;
    }
    Ok(())
}
