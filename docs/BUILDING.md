# Building LlandowEditor

LlandowEditor builds on Windows, macOS and Linux from the same code. CI builds,
tests and lints it on all three (`.github/workflows/ci.yml`). Tagged releases are
packaged and signed by `.github/workflows/release.yml`.
The release workflow also embeds the version in the editor. See
[automatic updates](UPDATES.md) for publishing packages to the update site.

## Requirements

- Rust 1.100.1. CI uses this exact toolchain: `RUST_VERSION` in both workflows.
  `rustup toolchain install 1.100.1 --component clippy --component rustfmt`.
- A C compiler for the host: some dependencies compile C or assembly in their build
  scripts. On Windows that is the MSVC build tools; on macOS the Xcode command-line
  tools; on Linux `gcc`.
- No other system libraries are needed to build. Window, Wayland, X11 and the GPU
  are loaded at run time or are pure Rust; file dialogs use the XDG desktop portal on
  Linux (pure Rust), not GTK.

## Build and test

### Build the editor from the source ZIP

Extract the ZIP and open a terminal in the directory containing `Cargo.toml`.
For a particular release, follow the version and profile settings in
`BUILD-INFO.md` at the root of the ZIP. Then run

```sh
cargo build --locked --release -p le-app --bin llandoweditor
```

The executable is `target/release/llandoweditor` (`.exe` on Windows). This
build needs only the host Rust target. The ZIP and executable contain no
bundled plugins or extensions. With [automatic updates](UPDATES.md) enabled,
a supported Windows x64 release can download a signed binary extension at
startup. The signed record must match the exact editor executable.

To build the separate analyser and MCP executables alongside the editor,
run the following commands. Keep all three executables together if you move them.

```sh
cargo build --locked --release -p le-app -p le-analyser -p le-mcp
cargo run --release -p le-analyser -- --example          # native log analysis demo
cargo run --release -p le-app                # build and start it
```

### Test a full development checkout

Run the full workspace tests and CI checks from a repository checkout.
Plugin host tests build the [SDK examples](PLUGINS.md#the-examples) for
WebAssembly. The source ZIP omits the example workspace.

```sh
rustup target add wasm32-unknown-unknown
cargo build --locked -p le-ext --bin le-plugin  # local SDK and package tool
cargo test --locked --workspace
cargo test -p le-services                    # the online-service contract and the local outbox and queue
bash .github/scripts/check-extension-boundary.sh   # check for external extension dependencies
bash .github/scripts/check-private-boundary.sh    # nothing public links to or names internal/ or extensions/
bash .github/scripts/clippy.sh               # clippy, warnings as errors (see below)
cargo fmt --all --check                      # formatting (see below)
python spec/tools/validate.py                # the file format specifications: examples against their schemas (Python 3 and `pip install jsonschema`)
python tools/third_party_licences.py --check # THIRD-PARTY-NOTICES.md is up to date, licences are on the allow-list
cargo check --locked --manifest-path fuzz/Cargo.toml   # the fuzz targets compile (running them needs nightly)
```

### Tests that read your own files

A few tests use files that are not in the repository (real ECU files and tool exports).
Each takes its path from an environment variable and skips (or is `#[ignore]`d) when it
is not set, so a fresh clone never fails on them:

| Variable | Test | Needs |
|---|---|---|
| `LLANDOWEDITOR_TEST_ME7_BIN`, `LLANDOWEDITOR_TEST_ME7_CSV` | `le-core` `tests/compare.rs`, `le-app` compare and import-changes tests | a Bosch ME7 binary and its WinOLS CSV map list |
| `LLANDOWEDITOR_TEST_OTHER_BIN`, `LLANDOWEDITOR_TEST_OTHER_CSV` | `le-core` `tests/compare.rs` (last test) | a second, different-software file and its CSV |
| `LLANDOWEDITOR_TEST_EDC17_ORIGINAL`, `LLANDOWEDITOR_TEST_EDC17_TUNED` (a path list) | `le-core` `tests/resize.rs`, `le-app` `drop_in.rs` | a Bosch EDC17 file and tuned files of the same length |
| `LT_BTP_SAMPLE` | `le-core` `patches.rs` (`--ignored`) | a BinToolz `.btp` file |
| `LTEDITOR_CHECK_KP_WORKER`, `LTEDITOR_CHECK_KP_FIXTURES` | `le-core` `tests/kp_csv_parity.rs` (`--ignored`) | a KP conversion worker and paired KP/CSV files |
| `LT_RENDER_DIR` | the picture-rendering tests (feature `render-tests`) | nothing; where to write the PNGs (the temp folder by default) |

## File formats

The `.ltdef` (map definitions), `.ltproj` (project folder) and `.ltpack` (a project as one file) formats are specified in
`spec/`, separately licensed (see `spec/LICENSE.md`); start at `spec/README.md`. The
specifications, JSON Schemas and examples are checked by `python spec/tools/validate.py`
(needs Python 3 and the `jsonschema` package, version 4.18 or later; no network; CI runs it
on Linux), and by `cargo test -p le-core --test spec_examples --test format_example`, which
open every example with the real readers. A change to a format changes the specification,
the schema, an example and the code in one commit. `docs/LTDEF-FORMAT.md`,
`docs/PROJECT-FORMAT.md` and `docs/LTPACK-FORMAT.md` hold only the editor's own notes.

### The editor and its extensions

- `llandoweditor` (`-p le-app`), the editor in this repository. It opens straight to
  the start screen without an account. Sharing installation and opening counts and sending
  crash reports are optional, independent choices. Both work without a sign-in. Account
  services such as identification, conversion and signed feedback require an extension.

`le-app` is a library with one public entry point, `le_app::run(extensions)`, and
a three-line binary around it. An extension is an `le_services::ui::ExtensionFactory`
(its id, name, version, publisher, the command-line options it accepts, and a
`start`). The editor codes against `le-services`: the plain data types and the local
outbox and queue, the `OnlineServices` trait it makes every online call through, and
the `ui::Extension` trait an extension implements. It knows no extension by name, nor
any extension's flags. An extension declares what it does (`ExtensionInfo::uses`).
The user reviews all permissions and chooses **Enable** or **Disable** in
**Plugins > Manage plugins**. The choice is kept in `extensions.json` in the
settings folder. Disabled native connections stop on restart. Services that
need sign-in stay unavailable until the account is ready.

The editor builds independently of any external service provider.
CI enforces this with `.github/scripts/check-extension-boundary.sh` (no open package's
dependency tree lists an extension package, and no `Cargo.toml` outside `extensions/`
names one), and `.github/scripts/check-private-boundary.sh` (no public file links to or
names a path in `extensions/` or `internal/`, and every relative Markdown link
resolves). The editor's own tests use a fake `OnlineServices` (`le_services::testing`)
and a fake `ExtensionFactory`.

Development builds, never to be shipped:

- `--features dev-tools` on `le-app` adds the benchmark (`--bench`), `--ungated`
  (start no extensions for this run) and a command-palette test crash.

### Clippy

`.github/scripts/clippy.sh` runs `cargo clippy --workspace --all-targets -- -D warnings`.
It allows only the lints listed in `.github/clippy-baseline.txt`, which already fired in
code written before CI existed. That list only shrinks: fix the code a lint names,
delete its line, and CI then keeps it fixed.

### Formatting

The code is formatted with `cargo fmt` using `rustfmt.toml` (140 columns).
Run `cargo fmt --all --check` for the workspace. In a full development checkout,
CI repeats this check with `--manifest-path crates/le-ext-sdk/examples/Cargo.toml`
for the SDK examples and `--manifest-path fuzz/Cargo.toml` for the fuzz targets.

## Running on each system

| | Windows | macOS | Linux |
|---|---|---|---|
| Settings | `%APPDATA%\LlandowEditor` | `~/Library/Application Support/LlandowEditor` | `$XDG_CONFIG_HOME/llandoweditor` (or `~/.config/…`) |
| Project index cache, with the fingerprints of saved images (`.fingerprints.json`) and what was read from the definitions folder (`.definitions.json`) beside it | `%LOCALAPPDATA%\LlandowEditor\index` | as settings | as settings |
| Open folder | Explorer | Finder (`open`) | `xdg-open` |
| Fonts | Segoe UI, Consolas, Segoe MDL2 Assets | egui's fonts + bundled LT Icons | egui's fonts + bundled LT Icons |

The plugin host saves account credentials in Windows Credential Manager,
the macOS login Keychain or the Linux Secret Service.

The ribbon and map list draw icons at Segoe MDL2 Assets code points. Windows has
that font; elsewhere `packaging/fonts/lt-icons.ttf` (MIT, built from emoji-icon-font
by `packaging/fonts/build_icons.py`) puts a glyph with the same meaning at each of
those code points. When an icon is added to `chrome.rs` or `maps_ui.rs`, add its
code point to `build_icons.py` and rebuild the font, or give it a drawing in
`crates/le-ui/src/ribbon/symbols.rs`; the tests
`theme::tests::every_icon_has_a_glyph_without_the_windows_fonts` and
`ribbon::tests::every_icon_is_drawn_without_the_windows_fonts` fail until then.

Text may use only characters that a built-in font has: egui's Ubuntu-Light, Hack,
Noto Emoji and emoji-icon-font, or LT Icons. The Windows fonts have many more
symbols (`✓`, `✕`), which macOS and Linux would show as empty boxes. The tests
therefore run with the built-in fonts alone, on Windows too
(`le_ui::theme::apply_built_in_fonts`), and fail when a window draws a character
that none of them has. Only the picture tests (`--features render-tests`) keep
the Windows fonts.

## Checking other platforms from Windows

```sh
rustup target add x86_64-unknown-linux-gnu aarch64-apple-darwin
bash packaging/cross-check/cross-check.sh
```

A plain `cargo check --target x86_64-unknown-linux-gnu` (or `aarch64-apple-darwin`)
fails in `ring`'s build script, which needs a C cross compiler. The script points
`CC_<target>` and `AR_<target>` at a stand-in (`packaging/cross-check/fakecc.py`)
that writes empty objects. `cargo check` never links, so the Rust code is fully
type-checked; nothing it makes can run. Real builds happen in CI on each OS.

## Local performance checks

Run the scripted benchmark (`--bench`, `crates/le-app/src/app/bench.rs`) in a release build
with the development tools. Generate 2 MiB and 8 MiB fixtures with `packaging/ci/make_fixture.py`.
The local checker, `packaging/ci/check_bench.py`, applies the following limits.

| Bar | Measured as | Limit |
|---|---|---|
| Open 8 MiB < 300 ms | file read + our first frame | 300 ms |
| Find-all < 150 ms | every find in the report | 150 ms each |
| 60 fps, keypress-to-paint < 16 ms | 95th percentile of our per-frame work, each phase | 16 ms |

The report also includes window and GPU start-up and whole-frame CPU time. Use
`--strict-frames` on a reference machine to enforce a 16.7 ms whole-frame CPU limit.
CI builds the development tools. Run the graphical benchmark locally with the
following commands, changing the fixture size to 2 for the smaller case.

```sh
cargo build --release -p le-app --features dev-tools
python packaging/ci/make_fixture.py 8 fixture8.bin
target/release/llandoweditor fixture8.bin --bench out.json --no-vsync
python packaging/ci/check_bench.py out.json
```

### Local plugin discovery timing

To measure folder enumeration, archive reads, manifest parsing, duplicate checks and hashing, run

```sh
cargo test --locked --release -p le-ext --test package measure_package_discovery -- --ignored --nocapture
```

This probe creates 0, 10 and 100 local packages with a 256 KiB payload each. It prints the first
measurement and the median of five more. Fixture creation and WebAssembly compilation are outside
the timed interval. The operating system may already have files in its cache. These numbers describe
the worker's discovery cost. Use the desktop benchmark above for UI frame times.

### Project browser

Run the following tests separately for comparable local timings. They use generated
projects and report medians. Keep the same build profile when comparing revisions.

```sh
cargo test --locked -p le-app --lib browser::tests::profile_project_browser -- --ignored --nocapture
cargo test --locked -p le-core --lib index::tests::profile_refresh -- --ignored --nocapture
cargo test --locked -p le-core --lib index::tests::profile_browser_rows -- --ignored --nocapture
cargo test --locked -p le-core --test index ten_thousand_projects -- --ignored --nocapture
```

- The egui test measures the selection frame, time until details appear, a cached
  frame and the time to submit one row change. It tries zero and four other open
  projects, with and without 10 ms of simulated latency per metadata group or
  folder resolution. It excludes GPU presentation and opening a project.
- The refresh test uses 256 projects in 16 folders, with and without a 4 ms
  delay per project lookup. Directory discovery is timed. Creating the fixture
  and writing the saved index are outside that interval.
- The row test computes the visible list and counts for all five tabs over
  10,000 in-memory entries. The final test also builds 10,000 project folders
  and exercises the saved index on the local filesystem.

These delays model round trips. Actual network timings depend on the filesystem,
link, caching and directory contents. The functional tests check for stale results
and repeated reads without setting machine-specific timing limits.

### Testing a network projects folder

Use an absolute path to a dedicated, stable test folder on a mounted share.
The probe requires readable summaries and at least eight projects with a
manifest. Keep the share and build profile the same for each comparison.

```powershell
$env:LT_BROWSER_BENCH_ROOT = 'X:\TestProjects'
cargo test --locked -p le-app --lib browser::tests::network::profile_network_share -- --ignored --nocapture
Remove-Item Env:\LT_BROWSER_BENCH_ROOT
```

The probe reads the selected folder without creating projects, saving a cache
or injecting delays. Seven runs measure directory discovery, full refresh and
unchanged refresh. Fifteen selections measure the first frame, time until
the details appear, a cached frame, Open routing and a single-row refresh.
The browser treats four other projects as open for the second set of selections.
Routing stops at the browser action. Loading version bytes and rendering the
editor are outside that interval.

The first measurement, median and maximum are in milliseconds. A full refresh
starts with an empty in-memory index. Windows and the server can still serve
cached data. Alternate builds to reduce the effect of cache warmth or other
activity on the server.

### Measuring Open through the first editor frame

Use a writable test parent. This probe creates its own temporary directory,
generates three projects there and checks cleanup on completion. It never
opens existing projects in the parent. A graphics adapter is required.

```powershell
$env:LT_OPEN_BENCH_PARENT = 'X:\TestProjects'
cargo test --locked -p le-app --features render-tests --lib --config 'profile.test.package.le-core.opt-level=3' --config 'profile.test.package.le-app.opt-level=2' open_bench::profile_open_to_frame -- --ignored --nocapture
Remove-Item Env:\LT_OPEN_BENCH_PARENT
```

The probe warms the renderer and runs nine trials. Each opens a 4 KiB
project, a 4 MiB project, then a 4 MiB project with 16 saved changes and
16 journal edits. The history cases measure an empty image cache, a normal
reopen and a full cache entry (seeded outside timing if needed). Each
trial checks writer access, the original, the exact working image and the
number of replayed edits. OS and server caches remain enabled.

The `OPEN` rows are in milliseconds. `through_grid_ms` is the editor's
existing load timer and is included in `load_ms`. `total_ms` covers the
Open action, first egui layout and offscreen render including pixel readback.
The following UI frame and immediate close are measured separately. This
excludes launching the process, live service requests, saving user settings
and presenting the frame to a physical display.

### Measuring version saves and immediate closes

Use an absolute, writable test parent and a graphics adapter as above.
The probe creates three disposable 4 MiB projects in its own directory,
leaves existing projects alone and checks cleanup. A UNC path exercises
the same operations over SMB.

```powershell
$env:LT_SAVE_BENCH_PARENT = 'X:\TestProjects'
cargo test --locked -p le-app --features render-tests --lib --config 'profile.test.package.le-core.opt-level=3' --config 'profile.test.package.le-app.opt-level=2' open_bench::save_close::profile_save_close -- --ignored --nocapture
Remove-Item Env:\LT_SAVE_BENCH_PARENT
```

Each of 34 trials measures three closes after replaying 16 journal
records on 16 saved deltas, a close with a single edit, a multi-range
edit, a view change or a flushed edit, and a close after Save Version.
Saves alternate between a newly submitted edit and an already flushed
edit. Saves 17 and 34 create full checkpoints. Each open exercises the
editor and renderer. Verification reopens reacquire the writer lock and
check the bytes, journal count and saved versions outside the timers.

The `STORE` rows report milliseconds. `save_ms` measures the version
operation after submitting the edit. `reload_ms` measures the grid
reload. `close_ms` covers the editor's Close command, including its
flush and lock release. Browser refresh completion, global settings
writes and fixture setup are excluded. Compare repeated runs on the
same share and inspect the slowest individual closes as well as medians.

## Fuzzing

`fuzz/` holds cargo-fuzz targets (SPEC3 SEC-6): `formats` (Intel HEX, S-record),
`pack_import` (JSON packs, WinOLS CSV), `project_open` (a project with one file
replaced by the input), `expr` (`.ltdef` formulas), `fault_tables` (fault table
definitions and images) and `plugin_host` (arbitrary WebAssembly offered as a
plugin). CI checks formatting and, on Linux, that every target still compiles
(`cargo check --locked --manifest-path fuzz/Cargo.toml --bins`); it does not run
them. Run each target locally on Linux or macOS with nightly Rust. For example, the following runs the format parser for ten minutes.

```sh
cargo install cargo-fuzz
cd fuzz && cargo +nightly fuzz run formats -- -max_total_time=600
```

## Packaging

`release.yml` uses **cargo-packager** (CrabNebula, from the Tauri bundler). Why it and
not cargo-bundle:

- One configuration (`packaging/packager.json`) makes every format we need: MSI (WiX)
  on Windows, `.app` and `.dmg` on macOS, `.deb` and AppImage on Linux.
  cargo-bundle has no AppImage and no DMG, and its MSI support is experimental.
- It signs the macOS app with a Developer ID certificate and notarises it with
  `notarytool` from environment variables. cargo-bundle does neither.
- It is maintained and used in production by Tauri apps; cargo-bundle sees little
  development.

The Windows program and MSI are signed with `signtool` in the workflow, before and
after packaging, so the signed program is what goes into the MSI.

The version comes from the tag (`v1.2.3` gives 1.2.3); by hand, from the workflow
input. A tag requires every signing secret and fails without one; a hand-started run
makes unsigned packages with a warning, for trying the packaging.

### Secrets

Set these in the repository's Actions secrets. Never commit any of them, nor the files
they come from.

| Secret | Used for | How to make it |
|---|---|---|
| `WINDOWS_CERTIFICATE` | Authenticode signing of the `.exe` and `.msi` | The code-signing certificate and key exported as `.pfx`, then base64 (`[Convert]::ToBase64String([IO.File]::ReadAllBytes("cert.pfx"))`). An EV certificate on a hardware token cannot be exported: then replace the two `signtool` steps with the vendor's cloud signing (e.g. Azure Trusted Signing). |
| `WINDOWS_CERTIFICATE_PASSWORD` | The `.pfx` password | |
| `APPLE_CERTIFICATE` | Signing the `.app` | "Developer ID Application" certificate with its key, exported from Keychain Access as `.p12`, then base64. |
| `APPLE_CERTIFICATE_PASSWORD` | The `.p12` password | |
| `APPLE_SIGNING_IDENTITY` | Which certificate to sign with | Its name, e.g. `Developer ID Application: Example Ltd (TEAMID1234)`. |
| `APPLE_API_KEY` | Notarisation (App Store Connect API key ID) | App Store Connect → Users and Access → Integrations → Keys; role Developer. |
| `APPLE_API_ISSUER` | Notarisation (issuer ID) | Same page. |
| `APPLE_API_KEY_P8` | Notarisation (the private key) | The text of the downloaded `AuthKey_<id>.p8`. |
| `LINUX_SIGNING_KEY` | Detached GPG signature on `SHA256SUMS-linux` | `gpg --armor --export-secret-keys <key id>` of a signing-only key kept for releases. Publish its public key on tuning.wales. |
| `LINUX_SIGNING_KEY_PASSPHRASE` | That key's passphrase | |

`GITHUB_TOKEN` (automatic) creates the draft release.

### Not yet verified

The workflows have not run yet. The first push will show what needs adjusting.

## Third-party licences

`THIRD-PARTY-NOTICES.md` lists every package the editor is built from, with its licence.
It is generated from `cargo metadata`; after a dependency change run
`python tools/third_party_licences.py` and commit the result. CI fails when it is stale or a
package has a licence outside the allow-list in `deny.toml` (the "Dependency licences and
advisories" job also runs `cargo deny`). `python tools/third_party_licences.py --full OUT.md`
writes every package's licence files, for packaging. The same notices are shown in the
program under Help > About > Licence.

## Security advisories before a release

CI checks the dependencies against the RustSec advisory database: the "Dependency licences and
advisories" job in `.github/workflows/ci.yml` runs `cargo deny` on pushes to `main`, on pull
requests and when started by hand. The release workflow does not repeat the check, and an
advisory can be published long after the last push, so run it again on the commit you are about
to release:

```sh
cargo deny --locked --workspace check advisories
cargo audit
```

Each tool is a separate install (`cargo install --locked cargo-deny` and
`cargo install --locked cargo-audit`) and downloads the current database when it runs. The first
command makes the same check as CI, with the rules in `deny.toml`. `cargo audit` is an optional
second look at `Cargo.lock`. It does not read `deny.toml`, so it also reports the advisories
accepted there.

A vulnerability stops the release. Update the package with `cargo update -p <package>` and run
the tests again. If no fixed version exists and the risk is acceptable, add the advisory's id
to `[advisories].ignore` in `deny.toml` with the reason and when to look at it again. A yanked
version is only a warning. An unmaintained package counts only when the workspace depends on it
directly.
