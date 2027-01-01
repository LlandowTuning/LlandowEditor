# Writing plugins for LlandowEditor

A plugin is a WebAssembly module with a small manifest. The manifest lists
every permission the plugin needs. **Enable** approves the complete list for
that plugin. **Disable** stops the plugin from receiving further calls.
For example, a plugin can read the open file and propose changes to a map.
The user reviews those changes before applying them as one undo step.
Network access is limited to the hosts declared in `plugin.toml`.

**You can sell a closed-source plugin.** Under the [plugin exception](../PLUGIN-EXCEPTION.md),
your plugin must use only the documented WebAssembly interface to communicate
with the editor and contain no AGPL-covered editor code. You may include the
[MIT-licensed Rust SDK](../crates/le-ext-sdk). Copying editor code, linking
against `le-core` or changing the plugin loader falls outside the exception.
See [licensing](../LICENSING.md) for the source requirements in those cases.

The interface is version 1, revision 7. See Appendix B of
[SPEC3.md](../SPEC3.md) for the original design.
Additions are made as revisions of the same interface and leave existing plugins
working. How the numbers work is under "Versions and compatibility" below.

A **command** can propose edits. A **service** can provide a checksum,
identify an ECU, [convert images](#adding-an-image-format) or
[convert map definitions](#adding-a-map-format).
A **detector** can propose maps through **Find maps**. Both map converters
and detectors can run without an account.

## One package across Windows, macOS and Linux

Build a WebAssembly plugin once for `wasm32-unknown-unknown`. Distribute the
same `.ltplugin` file to all three platforms. The editor provides the native
window, package manager and permission prompts. Choose the smallest feature
set for your service.

| What you provide | What to declare |
| --- | --- |
| A manual tool or map detector | Commands and optionally a ribbon |
| A checksum, ECU identifier or converter | One or more services |
| An account on your service | Browser or form sign-in, exact HTTPS hosts and network access |
| Customer downloads after sign-in | The account with delivery enabled |

Plugins have separate accounts. A tuner can distribute the first plugin from
their site and use it to offer further packages after sign-in. No central
catalogue is required. A user chooses which package to review and install.
Delivery cannot replace existing plugins or install an editor-managed
connection. The editor's [signed release list](UPDATES.md) can update only
WebAssembly packages already installed at a recognised earlier version.
A changed package needs fresh approval before it runs.

The editor ships without plugins or extensions. With automatic updates
enabled, a Windows x64 release can separately download a signed native
extension at startup if the publisher has signed it for that exact editor
executable. Review the connection in **Plugins** before enabling it.

Browser sign-in uses the default browser. Sessions are local to the user and
computer. Windows uses Credential Manager, macOS uses Keychain and Linux
uses the Secret Service over D-Bus. On Linux the keyring must be available
and unlocked to save credentials. Test an unavailable keyring as well as a
new account on each OS. Keep the editor usable offline.

## Installing a local plugin

1. Open **Workspace → Plugins → Install package…** or drag a local
   `.ltplugin` file onto the editor.
2. Review the package and choose **Install**, or **Replace** for a new
   version of an existing plugin. The editor saves the bytes you reviewed.
   A package hash identifies those files. The author and version are
   self-reported.
3. Select the plugin in **Plugins**. Read **Required permissions** and
   choose **Enable** to approve the whole list. Installation alone gives
   the plugin no access. If any permission is unsuitable, leave the plugin
   disabled.
4. If the plugin declares an account, choose **Sign in** and complete any
   required settings. Its commands, services and downloads all require
   an active session with that provider.

Choose **Disable** to stop the plugin and withdraw approval. Disabling keeps
its files, settings and saved account details. Use **Sign out** first if
you also want to end the session. To uninstall the package, choose
**Remove package… > Remove**. Removal leaves settings and account information
in place.

For development, place a folder holding `plugin.toml` and its `.wasm` directly
under the plugins folder and press **Rescan**. You can also place a standalone
`.ltplugin` directly there. Keep just one copy of each id. If a package and
folder or two packages claim the same id, neither can run. Move development
folders yourself when switching to packages. The installer leaves them intact.

The editor reads and hashes plugin files in the background. A rescan cancels the previous
discovery and immediately withdraws the old list. The editor checks for duplicate IDs across
the complete folder before validating individual modules. Local ECU identification waits for these checks. If you switch folders, only the latest list can appear.

By default the editor looks in `%APPDATA%\LlandowEditor\plugins` on Windows,
`~/Library/Application Support/LlandowEditor/plugins` on macOS and
`~/.config/llandoweditor/plugins` on Linux. **Change folder…** points it elsewhere.

## Create and test a plugin

Use the Rust toolchain and the editor source tree. Run these commands from
the repository root, choosing a new project directory and a new output file.
The first build creates the local `le-plugin` tool. On Windows its executable
is `target\debug\le-plugin.exe`.

```sh
rustup target add wasm32-unknown-unknown
cargo build --locked -p le-ext --bin le-plugin
target/debug/le-plugin new ../my-plugin --sdk-path crates/le-ext-sdk
target/debug/le-plugin build ../my-plugin
target/debug/le-plugin check ../my-plugin
target/debug/le-plugin test ../my-plugin hello README.md
target/debug/le-plugin pack ../my-plugin --out ../my-plugin.ltplugin
target/debug/le-plugin inspect ../my-plugin.ltplugin
```

The sample command logs the length of the fixture. The generated project has
its own Cargo workspace. `new` (alias `scaffold`) uses the directory name as
the plugin id unless you supply `--id`. The dependency uses an absolute path to
the SDK. You can supply a standalone copy of the MIT SDK directory containing
`Cargo.toml`, `LICENSE` and `src/`. If you move it, update the path in the
plugin's `Cargo.toml`. You may omit `--sdk-path` while the CLI's original
checkout is still there.

For maintainers, the SDK has its own crate version in
`crates/le-ext-sdk/Cargo.toml` so it can build independently. Bump it
separately when releasing an SDK change and refresh the workspace and
example lockfiles. Editor release tags do not set the SDK version.

- **build** runs Cargo for `wasm32-unknown-unknown` in release mode, validates
  the compiled module and writes it beside the manifest under the declared
  name. Rebuilding updates the previous binary. Move any existing text module
  or link out of the way first. Only build trusted Rust sources. Build scripts and procedural macros
  run on your computer outside the WebAssembly sandbox.
- **check** (alias **validate**) and **inspect** accept a folder or package.
  Both use the editor's manifest, compatibility, import and export checks
  without executing the guest. Both print the grant hash. Inspect also prints
  the parsed manifest as JSON. An unavailable service contract is reported
  individually so other services and commands remain usable.
- **pack** checks a built folder and writes just the manifest and module.
  Without `--out` it creates `<id>.ltplugin` inside the folder. It refuses to
  overwrite an existing file. It also works for modules built in other languages.
- **test SOURCE ENTRY FIXTURE [key=value ...]** runs one command or service
  by id with a local file of up to 64 MiB. The offline test runner grants
  all declared permissions in memory for the test. It refuses to run any
  plugin that requests `net`, `install.serial` or `machine.id`, even if the
  selected entry never uses that capability. Use **check** or **inspect**
  to validate those plugins, and **pack** to distribute them. Tests use
  default settings, no account session and no editor state. The fixture
  stays unchanged. Commands see the whole file, an empty map list and any
  supplied parameters. Edit and map proposals are checked and counted.
  To test the package created above, run
  `target/debug/le-plugin test ../my-plugin.ltplugin hello README.md`.
  Services run through the editor's adapters. Identification uses the file
  name and bytes. File conversion reports the resulting elements. Map
  conversion takes an extra target binary path and parses the resulting
  definition. A checksum test computes over the bytes before the final
  `storage_bytes` bytes, with big-endian storage and no stock original.

## Package format v1

`le-plugin pack` produces a deterministic ZIP32 file. The editor accepts this
exact profile and reads it in memory without extraction. Repacking with a
general archive tool can change required metadata.

1. Store exactly two root entries in order, `plugin.toml` (UTF-8) followed by
   the single binary WebAssembly core module named by `wasm`. Preserve both
   files byte-for-byte. Each file is limited to 16 MiB and the archive to
   32 MiB plus 1,024 bytes.
2. Use method 0 (stored), flags `0x0800` (UTF-8), version needed and made by
   `0x0014` (DOS 2.0), timestamp 1980-01-01 00:00:00 and zero attributes.
   Include the CRC-32 and actual sizes in both headers for each entry.
3. Write both local records, then their matching central directory records
   in the same order, then the single-disk end record. Disk numbers are zero.
   Omit comments, extra fields, padding, data descriptors and any other bytes.

The existing grant hash is the SHA-256 of the manifest byte length as a
little-endian unsigned 64-bit integer, the manifest bytes, one zero byte and
the module bytes, in that order. Packaging leaves it unchanged.

## Manifest

For example, a map command declares its entry point and parameter like this.

```toml
id = "map-percent"            # letters, digits, '-', '_', '.'; unique
name = "Map percentage"
version = "1.0.0"
interface = 1                 # the extension interface it was built for
wasm = "map_percent.wasm"     # beside plugin.toml
author = "You"
description = "Adds a percentage to every cell of the map the cursor is in."
capabilities = ["maps.read", "edits.propose", "log"]
# revision = 7                # optional: the lowest revision of the interface it needs (default 1)
# min_editor = "0.1.0"        # optional, informational: the editor version it was tested with

[[commands]]
id = "add"                    # passed to the plugin
title = "Add 1% to the selected map"
kind = "command"              # "command" or "detector"
description = "Every cell of the map the cursor is in."
params = [{ id = "percent", label = "Percent", default = "1" }]
# pack = "My finds"           # detectors only: the map list its maps go in
```

Declare at least one command or service unless this is a delivery-only
account or an editor-managed connection. The `.wasm` may be at
most 16 MiB (`MAX_WASM_BYTES`); a larger one is refused. When the plugins are
scanned, each module is compiled on a background thread: the list shows
"checking…" for a plugin until that has answered, and a plugin cannot be enabled
or run before. The editor keeps the compiled modules of the last 32 plugins it
has checked (older ones are dropped and compiled again when needed).

### Optional ribbon tab (revision 6)

Add a `[ribbon]` table to give users shortcuts to your plugin’s commands in the
editor. For the map percentage command above, append this to `plugin.toml`.

```toml
[ribbon]
title = "Map tools"

[[ribbon.groups]]
title = "Adjustments"
commands = [{ command = "add", label = "Add percentage", icon = "calculator" }]
```

The editor shows **Plugin tools** when a checked plugin supplies a ribbon.
Use the picker on the left to switch plugins. To add a second group, repeat
`[[ribbon.groups]]` with its own title and commands.
With a selection, commands target that selection. Otherwise they target the
whole file. A command with parameters opens its form before running. If the
plugin needs approval, sign-in or settings, the editor opens its page in
Plugins so the user can finish setup. An existing preview stays open until
the user reviews it.

The editor displays groups and buttons in the order you declare them. Each
button runs a `[[commands]]` entry by its exact `id`, with the usual permissions,
parameters and proposal preview. A button cannot call a service. A command can
appear only once across the tab, and you can leave commands off the ribbon.

- Give the tab 1 to 6 groups with distinct titles. Each group holds 1 to 6 buttons.
- Keep tab titles, group titles and button labels to 1–32 characters on a single
  line. Omit `label` to use the command title if it fits.
- Omit `icon` for the editor default or choose `find`, `chart`, `grid`, `edit`,
  `settings`, `table`, `calculator`, `chip`, `info`, `import` or `save`.

Declaring a ribbon requires interface 1 revision 6 even if the manifest omits
`revision` or specifies a lower number. For older editors, leave out the ribbon
and run commands through Plugins. Adding or changing a ribbon changes the
manifest, so users must review and enable the changed plugin again.

## Capabilities

| Capability | Lets the plugin |
|---|---|
| `image.read` | read bytes of the open file, now and in the original |
| `maps.read` | read the map definitions of the open file and their values; also tells it which map the cursor is in |
| `edits.propose` | propose byte or map-value edits |
| `maps.propose` | propose map definitions |
| `log` | write to the plugin console |
| `input.read` | read the file a converter service is asked to read (revision 3) |
| `net` | connect to the hosts it lists in `hosts`, over HTTPS (revision 4; see "The network") |
| `install.serial` | see this installation's serial number (revision 4) |
| `machine.id` | see an identifier of this computer, different for every plugin (revision 4) |

There is nothing else: no files, environment or gateway, and no network but
through `net`. The only clock a plugin gets is `time_unix` in its context, and
only with `net`.

## Writing one in Rust

Make a `cdylib` that depends on `le-ext-sdk`, write one function and export it
with `plugin!`:

```rust
use le_ext_sdk::{Context, plugin};

fn run(ctx: &Context) -> Result<(), String> {
    let percent: f64 = ctx.param("percent", 1.0)?;
    let index = ctx.selected_map.ok_or("put the cursor in a map first")?;
    let values = le_ext_sdk::map_values(index)?;
    let new: Vec<f64> = values.iter().map(|v| v * (1.0 + percent / 100.0)).collect();
    le_ext_sdk::propose_map_values(index, &new)
}

plugin!(run);
```

Use `le-plugin build` or build it with
`cargo build --release --target wasm32-unknown-unknown` and copy the `.wasm`
beside `plugin.toml`. See [the examples](#the-examples) for ways to test a plugin.

`Context` holds the command id, the parameters as typed, the file length, the
ranges to work on (the selection, or the whole file), whether that is a
selection, the cursor offset, the index of the map under the cursor (only
with `maps.read`), and `ecu`: what the project knows about the ECU (maker,
model, processor, byte order; any may be `None`). An `Err` you return is shown to the user. A panic stops the
plugin and is shown as a crash.

SDK functions: `image_len`, `read_image`, `read_original` (image.read);
`maps`, `map_values` (maps.read); `propose_bytes`, `propose_map_values`
(edits.propose); `propose_map` (maps.propose); `log` (log); for services,
`input_len`, `read_input`, `read_all_input` (input.read), `set_result`,
`set_result_json` and `write_output` (no capability). `Context` also has
`interface`, `revision` and `service` (see below), and, from revision 4,
`settings` (`ctx.setting("id")`), `account`, `install` (`ctx.serial()`,
`ctx.machine_id()`) and `time_unix`. For the network there is the `http` module
(`http::send`, `http::Request`) and for sign-in the `account` module (see below).
The crate has the constants `INTERFACE_VERSION`, `INTERFACE_REVISION` and `CONTRACT_CHECKSUM`,
`CONTRACT_IDENTIFY`, `CONTRACT_FILE_CONVERT`, `CONTRACT_MAP_CONVERT`.

## Reviewing permissions

Scanning and checking a plugin compiles the module in the background without
running its code. Even a plugin that declares no capabilities needs explicit
approval. Review **Required permissions** before enabling it. The editor lists
the following details where applicable.

- Every requested capability and every host the plugin may contact.
- The account provider, sign-in method and where the session is stored.
- Settings and any values held in the operating system's credential store.
- Available commands and account downloads.
- Services such as checksum methods that can run with the granted permissions.
  A WASM grant never starts a project import or a map scan.

**Enable** approves all listed permissions together for these exact files.
You can reopen **Permissions** at any time. If either `plugin.toml` or the
module changes, the plugin stays disabled until you review and enable it
again. This also applies to older installations where you approved only
some permissions. The editor never expands an older approval automatically.

## Detecting maps

**Find maps** starts a search across all ready native map detectors and
enabled WebAssembly detector commands. Each runs on the whole current
working image. A detector can participate without an account extension.
Opening a project never starts this search.

A detector command has two kinds of options. Its lasting options are the
plugin's `[[settings]]` (see [Settings](#settings)): the user fills them in
once under **Settings** on the plugin's page, and every run gets the saved
values. Its `params` are values for one run: **Find maps** passes each at
its default and **Structural scan…** asks for them. The plugin's page
shows no fields and no **Run** for a detector command, only a
**Find maps…** button.

Declare a command with `kind = "detector"` and request `maps.propose`.
The editor checks the loaded package hash, current grants and provider
readiness before running the command. A disabled or unavailable provider
is skipped. Ordinary commands cannot propose maps. The old on-open
detector preference is inactive.

An extension can declare its detector IDs and tree label through
`ExtensionFactory::map_provider`. These display hints work offline and
leave ownership, execution permissions and resync keys unchanged. The
editor keeps local sets under **Project maps** and file conversions under
**Imported maps**.

Use `pack` as the stable key for your read-only source pack. Each successful
full scan supplies a complete snapshot for the active memory, including
any additions, corrections and removals. Return an error when the result
is unavailable. Returning a successful empty set clears earlier maps for
that memory. Commands sharing one pack contribute to a single snapshot.

**Sync map packs** applies all complete snapshots in one undoable step.
The editor checks the target again before saving and keeps hidden maps
out of the active list across scans. Users can edit a definition in
**Map properties…** and save it to a local set, or use **Copy to…** on a
pack to copy several definitions.

An identification provider can return multiple read-only packs and
a diagnostic report for the active memory.
**Saved DTC table** opens a completed report offline. For a targeted cursor,
selection or address table search, choose **Maps → Structural scan…**.
The K dialog also offers a cursor scan or manual map definition.
See the [route and privacy guide](IMPORTS.md) for details.

**Structural scan…** also offers every enabled detector command. No
manifest key is needed. A native provider, when there is one, stays the
first choice, and the sheet names each detector and says whether it is
local or online. A detector command chosen there searches the selection
only: the user selects bytes in the hex view, the sheet asks for the
command's `params`, and the run gets `selection` true and the selected
ranges in `ranges`. Search inside `ranges`. The values of every map you
propose must start inside one of them (its `address`): one map outside
them fails the run and changes nothing. `ranges` says where to look, not
what can be read: with `image.read` the whole image stays readable. The
result is merged into the detector's pack by address, so maps found
elsewhere stay and an empty result removes nothing. The cursor scan stays
with the native provider.

## States, settings and sign-in (revision 4)

After you enable a plugin, the editor checks whether it is ready.

| State | Meaning |
|---|---|
| Ready | Commands and services can run. |
| Needs sign-in | The account has no active session or the service has asked the user to sign in again. |
| Needs configuration | A required setting is empty. |
| Unavailable | The provider cannot currently answer or its status check failed. |

The editor lists services that are waiting for setup and explains why.
If a plugin declares `[account]`, **all** its commands, services and package
downloads require sign-in. This includes any local commands bundled with
that plugin. Authors who need a tool to work independently offline can ship
it in a separate plugin without an account.

The editor can still call account operations needed to sign in, check status
or sign out. The registry exposes provider state through
`ServiceRegistry::state_of` and reports skipped providers alongside ready ones.

### Settings

```toml
[[settings]]
id = "region"                 # unique among the plugin's settings
label = "Region"
kind = "choice"               # "text" (default), "choice" or "secret"
choices = ["eu", "us"]        # choice only
default = "eu"                # optional
required = false              # true: the plugin is not ready while it is empty
help = "Which region to use." # optional
```

At most 32 settings, each value at most 4 KiB. Press Configure… in the Plugins
window to fill them in. A secret setting is kept in the operating system's
credential store (the same `keyring` mechanism the online extension uses) under a
name that includes the plugin id, and never in a plain file; the form shows only
whether it is set. The other settings are in `plugin-settings.json` in the
settings folder (versioned; see PROJECT-FORMAT.md). The plugin gets every
setting, secrets included, in its context as `"settings": {"id": "value"}`
(`ctx.setting("id")`); the value is the one typed, else the default, else "".
Settings are removed only when you press Forget settings and confirm.

### Signing in

```toml
[account]
title = "Example account"     # the service as you know it
mode = "form"                 # "form" or "browser"
status = true                 # optional: the plugin answers a status call
# delivery = true             # optional, revision 6, offer packages to signed-in users
fields = [                    # form only: 1 to 4 fields
  { id = "user", label = "E-mail address" },
  { id = "password", label = "Password", secret = true },
]
```

An `[account]` needs `net` and at least one host. The editor calls the plugin's
account operations as service calls with the reserved service id `$account`
(`{"service": {"id": "$account", "kind": "account", "contract": 1, "op": "sign_in", "args": {...}}}`;
`ctx.account_op()` in the SDK). All run off the UI thread, and the plugin's log
lines from them are not copied to the console.

| `op` | `args` | Answer (given with `result`) |
|---|---|---|
| `sign_in` | form: the typed fields by id, given once and never stored or logged; browser: `{}` | one of the three answers below |
| `sign_in_poll` | `{"resume": "<text from pending>"}` | one of the three answers below |
| `sign_out` | `{}` | anything; the editor forgets the session whatever it answers |
| `status` (only with `status = true`) | `{}` | `{"state": "ready" \| "needs_sign_in" \| "needs_configuration" \| "unavailable", "message": "…"}` |
| `packages` (only with `delivery = true`) | `{}` | A list of packages available to this account |
| `download` (only with `delivery = true`) | `{"id":"map-tools"}` | The selected archive as `{"package":"<base64>"}` |

The answers to `sign_in` and `sign_in_poll`:

- `{"state": "signed_in", "session": "<at most 16 KiB>", "account": "<name, at most 128 characters>", "expires_unix": 1900000000}`
  (`expires_unix` may be `null`). The editor keeps the session in the operating
  system's credential store under the plugin's id and gives it back, to that
  plugin only, in every later context as `"account": {"session": "…", "name": "…"}`.
  A session past its expiry is dropped and the plugin needs sign-in again.
- `{"state": "pending", "open_url": "https://<declared host>/…", "user_code": "…" or null, "poll_seconds": 5, "resume": "<at most 16 KiB>"}`.
  The editor shows the host, the code and a countdown with Cancel, opens
  `open_url` in the user's browser only if it is `https` on one of the plugin's
  declared hosts and only as the direct result of the user pressing Sign in, and
  calls `sign_in_poll` every `poll_seconds` (held between 2 and 30) for at most
  10 minutes or until Cancel.
- `{"state": "failed", "message": "…"}`: shown to the user.

The session is never written to a plain file, never shown, never logged, never in
a crash report or the plugin console, never given to another plugin, and the
editor's own debug output of it says nothing. `status` is asked when the plugins
are loaded (for a plugin that is signed in), after sign-in, and after a setting
changes; the answer is cached. If the call fails the plugin is unavailable, with
the reason.

#### Delivering plugins through your account (revision 6)

Set `delivery = true` in `[account]` to let users browse and download packages
from your own service. This requires interface 1 revision 6. A plugin dedicated
to sign-in and delivery can omit commands and services. It still needs a
declared host and `net` in its required permissions. Users approve both
when they enable the plugin.

The editor calls `packages` and `download` only when the user requests them
and the account is ready with an unexpired session. Your plugin chooses the
HTTPS endpoint on a declared host and authenticates using its own session.
The service should check that this account may download the requested ID.
Keep account information out of diagnostics and package metadata.

Return up to 128 offers from `packages`, using `account::packages(&offers)` in
the Rust SDK. An empty list means this account has no available packages.

```json
{
  "packages": [
    {
      "id": "map-tools",
      "name": "Map tools",
      "version": "1.2.0",
      "sha256": "0b623df17d785e380c3b712abd7ba7a3815aab8dc289ed015d1874d0868b2553"
    }
  ]
}
```

The list may use up to 256 KiB of JSON. Use unique plugin IDs (ignoring
case), single-line names of 1–128 characters and versions of 1–64 characters.
Use the ID, name and version from the package manifest. Compute the 64-digit
hexadecimal SHA-256 over the **entire `.ltplugin` archive**, including its ZIP
headers. The editor computes its permission grant hash separately.

For `download`, return the selected archive as standard padded base64 using
`account::download(&archive_bytes)`. The archive may be up to 8 MiB. If your
server also returns base64 inside JSON, allow for that overhead within the
8 MiB HTTP response limit. The editor checks the digest and presents the
package for review. Each downloaded plugin needs its own installation
and approval. The user reviews **Required permissions** and chooses **Enable**
for each one.

## The network (revision 4)

A plugin that asks for `net` lists the hosts it will talk to, and gets one import,
`http_request`. `net` and `hosts` go together: one without the other is refused.

```toml
capabilities = ["net"]
hosts = ["api.example.com"]   # 1 to 8 exact lower-case DNS names
```

A host is an exact name: no wildcard, no IP address, no `localhost`, no port, no
user name, plain ASCII (write an internationalised name in its `xn--` form).
For a plugin requesting `net`, **Required permissions** lists all allowed
hosts. Enabling the plugin approves network access to that entire list.

What the editor does for every request, each with a test:

1. Only `https` is sent.
2. The host must equal one of the declared hosts after lower-casing; IDNA is not
   applied and a non-ASCII host is refused.
3. Only port 443.
4. Redirects are not followed: a 3xx answer is given to the plugin as it is.
5. The server's certificate is always verified, against the web roots built into
   the editor. There is no switch for this anywhere.
6. The headers `Host`, `Content-Length`, `Connection`, `Transfer-Encoding`,
   `Upgrade`, `TE`, `Trailer`, `Keep-Alive`, `Expect` and any `Proxy-*` are refused.
7. A request body is at most 4 MiB and a response body at most 8 MiB; a larger
   response is an error and nothing of it is given on.
8. A request takes at most 10 seconds. The time spent waiting for the network does
   not count against the call's own time limit.
9. A call makes at most 16 requests.
10. Nothing is sent while the editor is locked, and an answer that arrives after a
    lock is dropped.
11. The name is resolved by the editor and every address must be public: not
    loopback, private (RFC 1918), link-local, unique-local, shared (carrier-grade
    NAT), multicast, unspecified, documentation, benchmarking or reserved; nor an
    IPv4 address in an IPv6 form of those. A declared name therefore cannot be
    used to reach this computer or the local network.

For an enabled plugin declaring `net`, the context also carries `"time_unix"` (seconds since 1970).

| Import | Signature | |
|---|---|---|
| `http_request` | `(src, len) -> i32` | send the request JSON; returns the length of the answer (read it with `http_response_read`), or a negative code |
| `http_response_read` | `(offset: i64, dst, len) -> i32` | bytes copied from the last answer, or after a negative code from a short text saying why; -1 when there is none |

The request: `{"method": "GET" | "POST" | "PUT" | "DELETE", "url": "https://…", "headers": {"Name": "value"}, "body": "<base64>"}`
(`headers` and `body` optional; GET and DELETE have no body). The answer:
`{"status": 200, "headers": {"content-type": "…"}, "body": "<base64>"}` with lower-case
header names; a 4xx or 5xx status is an answer like any other. The negative codes:

| Code | Meaning |
|---|---|
| -1 | not allowed: not https, not a declared host, not port 443 |
| -2 | a bad request: not the JSON above, a refused header, a bad method or body |
| -3 | the request could not be completed: no connection, a certificate that does not verify, a timeout |
| -4 | too large: the request over 4 MiB or the answer over 8 MiB |
| -5 | this call has already made 16 requests |
| -6 | the name leads to an address that is not public |

In the SDK: `le_ext_sdk::http::send(&Request::post_json(url, &value)?.bearer(token))`
gives a `Response` with `status`, `headers`, `body`, `text()` and `json()`, or an
`http::Error` with one variant per code.

## This installation and this computer (revision 4)

With `install.serial` the context has `"install": {"serial": "LE-XXXXX-XXXXX-XXXXX-XXXXX"}`.
The serial number is made once, from 80 random bits of the operating system's random
source, and kept in `installation.json` in the settings folder (versioned). It is
not derived from the computer and the editor sends it nowhere. It is shown in
Help > About with a Copy button. A missing or damaged file gets a new serial number,
and About says so. Written in Crockford base32 (no `I`, `L`, `O` or `U`), it is 16
characters of the 80 bits and 4 check characters, in groups of five after `LE-`.

With `machine.id` the context has `"install": {"machine": "<64 hex digits>"}`, or
`null` when the system gives no identifier. The editor reads a stable secret of the
computer and never gives it out: each plugin gets
`sha256("llandoweditor-machine-ident-v1" 0x00 <plugin id> 0x00 <secret>)` in lower-case hex,
so two plugins cannot tell it is the same computer, and the plugin cannot get back to the secret. The
secret is the Windows `MachineGuid` (read with the system's `reg.exe query`, read-only),
`/etc/machine-id` on Linux, and the platform UUID from `ioreg` on macOS; with
none of these there is no identifier. No library was added for this.

## Extensions

### Editor-managed connections

An editor distribution can bundle a connection to a native client.
Its package appears in the plugin manager. Review the permissions and
choose **Enable**, then sign in if the service requires an account.
You can open existing work and edit known maps offline.

Choose **Disable** to withdraw approval, or remove the connection package.
Restart the editor to finish disconnecting a running native client. Reinstall
a removed package from the matching editor distribution and restart to
review it again. A build without that client cannot activate the connection.

The connection manifest declares a top-level `connection` equal to its ID.
The display name begins with `extension ` followed by the provider name.
It requires revision 6. Use `le-plugin pack` on the directory containing
just the manifest. The packer generates an empty WebAssembly entry of eight
bytes to preserve the v1 format. The loader rejects any code, imports, data,
commands, services, settings, account fields or permissions in this package.
The editor matches its exact grant hash against the manifest supplied by the
build, then uses the registered client and the user's existing acceptance
decision. The package cannot choose an endpoint or receive a session.
A third-party tuner uses the ordinary SDK account contract for their own
service. It requires no native integration or editor rebuild.

### Native service implementations

Each native extension has a package and folder name beginning with `extension-`
and a display name beginning with `extension`. Keep persisted identifiers stable
when changing a display name so that user choices and project links still resolve.
WebAssembly plugins use the plugin ID rules above.

The signed startup account downloads separately and is on by default.
Choose **Sign in** to check your saved session or follow the sign-in steps.
Choose **Disable extension** to work offline until you enable it in Plugins.
Removing the connection keeps it removed. These defaults apply only to the
signed account for the exact editor build.

Before starting other native extensions, the editor shows the declaration from
`ExtensionInfo::uses`. This may include network access, account sign-in,
credential storage, editor access, installation identifiers and services
invoked automatically.

Choose **Enable** to approve all declared uses, **Disable** to keep the
extension off until enabled in Plugins, or **Not now** to defer the decision
until the next launch. The editor records the extension ID, reviewed version
and hash of the declared uses in `extensions.json`. A change to those uses
requires a fresh review. In **Plugins**, open **Permissions & data use** to
read the declaration again. Disabling a running native extension takes effect
after restart. The `--ungated` and benchmark modes start no native extensions.

## What happens to proposals

Nothing changes until the user says so. All the edits of one run are one
preview and, if applied, one undo step. Edits that overlap each other are
refused. A run may propose at most 100,000 byte edits and at most 100,000 value
edits; more stops the run with a message saying so. Map values are rounded and
clamped as typed values are; NaN leaves a cell alone. The editor validates map layouts against the image and checks
the proposal count and text limits. An invalid definition prevents that
pack from replacing the previous snapshot. If the image, memory, packs
or plugin grants change during the scan, start a new search.

## Limits

Each run gets 256 MiB of memory, 5 seconds, 20 billion units of fuel (about one
per instruction) and 32 MiB of output (proposed bytes, 8 bytes per proposed
value, map definitions and log text). Going over any of them stops that run
with a message saying which. The user can also Stop a run, and a run stops if
the editor locks. A module is at most 16 MiB; its memory may not be shared,
64-bit or multiple, and it gets WebAssembly's core feature set only (see
"Where the host stops a plugin").

Service calls (below) get the same limits, with these differences:
`convert` of a file or map converter gets six times the time (30 seconds), and
a file converter's output (what it writes with `output_write`) may be one
element plus 8 MiB (72 MiB). What a converter is given to read is capped too:
the file for a file `convert` at 256 MiB, the definitions file for a map
`convert` at 128 MiB, and the start of a file for `recognises` at 64 KiB.

## Services

A service is something the editor calls on a plugin, declared in `plugin.toml`
beside the commands. Services need interface 1 revision 3 (the manifest is
treated as `revision = 3` whenever it declares a service or asks for
`input.read`). The plugin must declare the capability required for each
service. The editor calls these services only while the plugin is enabled
and ready, including any required sign-in. An incomplete approval prevents
all services from running. If the editor lacks support for an individual
service contract, it skips that service, displays the reason in Plugins and
keeps the other compatible services available.

```toml
[[services]]
id = "sum16"                  # unique among the plugin's commands and services
kind = "checksum"             # checksum, identify, file-convert or map-convert
title = "16-bit additive sum" # shown to the user
description = "…"
contract = 1                  # the contract of the kind it speaks (default 1)
# extensions = ["dmp"]        # only for file-convert and map-convert, 1 to 16 lower-case extensions
storage_bytes = 2             # checksum only: bytes the value takes in the file (1 to 64)
corrects = false              # checksum only: the plugin works out how to correct (see below)
```

A checksum or identify service needs `image.read`. A file or map converter
needs `input.read`. Include the required entries in `capabilities` so the user
can review them together when enabling the plugin.
Fields that belong to another kind are refused. The kind `detect` is not
declared in a manifest (a detector is a command with `kind = "detector"`).

The editor calls `lt_run` with the context JSON of the command interface, with
`command` empty and a `service` object:
`{"interface":1,"revision":7,"command":"","params":{},"file_len":64,"ranges":[],…,"service":{"id":"sum16","kind":"checksum","contract":1,"op":"compute","args":{…}}}`.
Read the `op` and `args`, and answer with `result` (below). Return 0 for
success; `fail` and a non-zero return give the editor an error to show. What the
plugin reads with `image_read` and `image_len` is the file the call concerns (for
a checksum, the image being checked, and `original_read` reads the original when
the call has one); `input_len` and `input_read` read what a converter is asked
to read. Each call runs in a fresh instance: nothing is kept between calls.

### Operations

| Kind | Op | `args` | Answer (given with `result`) |
|---|---|---|---|
| checksum | `compute` | `block`: the checksum block (see below) | the checksum's value as raw bytes, exactly `storage_bytes` of them |
| checksum | `correct` (only if `corrects = true`) | `block`; `storage`: the value to store, as hex | JSON `[{"offset": 32, "bytes": "00ff"}, …]`: writes to make so that the file's checksum is valid. Offsets are in the file and must lie inside it |
| identify | `identify` | `file_name`: the file's name, or "" | JSON `null` (not one of mine), or `{"maker","model","processor","byte_order" ("big" or "little"),"software","hardware","confidence" (0 to 1, default 1),"notes":[…]}`; every field is optional and text is limited in length |
| file-convert | `recognises` | `file_name` | `true` or `false` as JSON text; anything else counts as false. The editor supplies up to the first 4 KiB |
| file-convert | `convert` | `file_name` | JSON `{"elements":[{"name","base_address" (or null),"offset","len"}…],"notes":[…]}`. The binary data is what the plugin wrote with `output_write`; each element is the slice `offset`, `len` of it. At most 64 elements of at most 64 MiB each |
| map-convert | `recognises` | `file_name` | JSON `true` or `false`. The editor supplies up to the first 4 KiB of the definition file. |
| map-convert | `convert` | `file_name`, `image_len`, `image_sha256` of the file the definitions are for | the definitions as UTF-8 text (an `.ltdef` document). The editor checks it as it checks any definitions file |

A checksum `block` is the editor's own record: `{"id","name","elementId",
"algorithm":{"kind":"routine","id":"…","params":null},"ranges":[{"start":0,"end":32}…],
"storage":{"offset":32,"order":"big","withComplement":false},"needsOriginal":false}`.
Ranges are in the order the checksum is to cover them. The SDK parses it as
`ServiceCall::block()`. A checksum that does not say `corrects` is corrected by
writing the value it computes at the storage offset.

A bad answer (not the length or shape the contract says, a write or slice outside
what exists, text that is too long, a time or output limit) is an error that names
the plugin and the service. It never changes the file.

### Adding an image format

Declare `input.read` and a `file-convert` service with the extensions you
support. See the [hex dump example](../crates/le-ext-sdk/examples/hexdump-import/plugin.toml).
A converter that runs offline needs no account. The editor calls `recognises`
with the basename and header. After the user chooses **Convert**, read the
selected file with `input_read`, write the image bytes with `output_write` and
return the element records described above. The editor checks each image
and computes its SHA-256. It retains the reviewed source with provider details.

For a group, the editor calls the same converter once per selected image
file. LOW and HIGH each require one image. The editor combines them in
the chosen order. A file converter never receives a parent version, a
companion map list or an `.ols` project. Contract 1 supplies flat bytes.
The editor records a supplied base address in the conversion notes.

The [offline plugin test](../crates/le-app/src/flow_tests/file_provider.rs)
creates and reopens a project and version using a WebAssembly module.

### Adding a map format

For a plugin that reads `.mapx` files, declare `input.read` in the manifest's
`capabilities` and add a service with interface 1, revision 3 or later.

```toml
[[services]]
id = "reader"
kind = "map-convert"
title = "MapX reader"
extensions = ["mapx"]
```

1. In `recognises`, check the filename and header. Return `true` only for files
   the converter understands. The editor also checks other ready converters.
2. When the user chooses **Convert**, read the selected file with `input_read`.
   Return [LTDef](LTDEF-FORMAT.md) text with the target image length and SHA-256
   from the request. Reading the original image itself requires `image.read`.
3. The editor checks the target and shows the pack under **Imported maps** for
   review. The editor records the converter's identity when the user imports it.

The [MapX test plugin](../crates/le-app/src/flow_tests/map_provider.rs) reads a
synthetic file with a 4 KiB header followed by LTDef text. Its editor tests
cover importing without an account and revoking permission during review.

### Imports for services

Revision 3 adds four imports to module `lt_ext_v1`. A negative result is an
error.

| Import | Signature | Capability | |
|---|---|---|---|
| `input_len` | `() -> i64` | input.read | the length of what the service is asked to read (0 outside a converter call) |
| `input_read` | `(offset: i64, dst, len) -> i32` | input.read | bytes copied |
| `result` | `(src, len) -> i32` | none | the answer of the call; the last call wins. -1 outside a service call or over the output limit |
| `output_write` | `(src, len) -> i64` | none | file-convert `convert` only: append to the converted binary; returns the offset the bytes were written at, or -1 anywhere else |

## The interface, for other languages (version 1)

A plugin is a core WebAssembly module. It exports:

| Export | Signature | |
|---|---|---|
| `memory` | memory | its linear memory |
| `lt_ext_version` | `() -> i32` | must return 1 |
| `lt_alloc` | `(len: i32) -> i32` | a buffer of `len` bytes for the host to write into |
| `lt_run` | `(ptr: i32, len: i32) -> i32` | run; the buffer holds the context as JSON; 0 is success |

The context is JSON:
`{"interface":1,"revision":7,"command":"add","params":{"percent":"1"},"file_len":4096,"ranges":[[0,4096]],"selection":false,"cursor":516,"selected_map":1,"ecu":{"maker":"Bosch","model":"ME7.5","processor":"C167","byte_order":"little"},"settings":{},"time_unix":1900000000}`.
`interface` is the interface the editor ran it as, and `revision` the highest
revision the editor provides; a plugin that needs a particular revision should
declare it in `plugin.toml` rather than check it. In a service call the context
also holds `service` (see above). Fields of `ecu` that are not known are left
out; read the context leniently. In the SDK `Context.revision` is 1 when the
field is missing (an older editor). Revision 4 adds `settings` (always present),
`account` (with a session), `install` (with `install.serial` or `machine.id`) and
`time_unix` (with `net`); an older plugin ignores them.

It may import these from module `lt_ext_v1`, and nothing else. A negative
result means out of range or no such map.

| Import | Signature | Capability | |
|---|---|---|---|
| `fail` | `(ptr, len)` | none | the message shown when `lt_run` returns non-zero |
| `image_len` | `() -> i64` | image.read | |
| `image_read` | `(offset: i64, dst, len) -> i32` | image.read | bytes copied |
| `original_read` | `(offset: i64, dst, len) -> i32` | image.read | the same from the original (-1 when the call has no original) |
| `maps_json` | `(dst, cap) -> i32` | maps.read | the map list as JSON; returns its length and writes it only if `cap` is enough |
| `map_values` | `(index, dst, cap) -> i32` | maps.read | shown values as little-endian f64, row by row; returns the count and writes only if `cap` (in values) is enough |
| `propose_bytes` | `(offset: i64, src, len) -> i32` | edits.propose | |
| `propose_map_values` | `(index, src, count) -> i32` | edits.propose | f64 values, one per cell, row by row; NaN keeps a cell |
| `propose_map` | `(src, len) -> i32` | maps.propose | a map definition as JSON |
| `log` | `(src, len)` | log | |
| `input_len` | `() -> i64` | input.read | revision 3 |
| `input_read` | `(offset: i64, dst, len) -> i32` | input.read | revision 3 |
| `result` | `(src, len) -> i32` | none | revision 3, service calls |
| `output_write` | `(src, len) -> i64` | none | revision 3, file-convert `convert` |
| `http_request` | `(src, len) -> i32` | net | revision 4 |
| `http_response_read` | `(offset: i64, dst, len) -> i32` | net | revision 4 |

A map in `maps_json`:
`{"index":1,"pack":"…","pack_name":"Stock","id":"…","name":"Torque limit","symbol":"","unit":"","address":512,"columns":4,"rows":2,"storage":"u16HiLo","signed":false,"factor":0.5,"offset":0.0}`.
A map for `propose_map`: `name`, `address`, `columns`, `storage` (`u8`,
`u16HiLo`, `u16LoHi`, `u32HiLo`, `u32LoHi`, `f32HiLo`, `f32LoHi`) are required;
`rows` (1), `signed` (false), `factor` (1), `offset` (0), `unit`, `symbol`,
`description`, `folder`, `column_major` (false), `rows_reversed` (false),
`confidence` (none; revision 7), `x_axis` and `y_axis` are optional. An axis:
`{"address":512,"storage":"u16LoHi"}`, with optional `signed`, `factor` (1),
`offset` (0), `name` and `unit`.

### Reversed stored rows (revision 5)

Use `interface = 1` and `revision = 5` in `plugin.toml` when a proposal
needs `rows_reversed = true`. An older editor refuses the plugin before
execution. If a plugin declares a lower minimum and proposes reversed rows,
this host stops the call and discards its proposals. Existing plugins
continue to use ordinary row order. In the [Rust SDK](../crates/le-ext-sdk)
0.0.2, `NewMap::new` keeps its signature and sets the flag to false.
The SDK omits the field when false. If constructing a `NewMap` with a
Rust struct literal, supply the new field explicitly.

Keep `address` at the first value in memory. The flag associates the first
stored row with the last Y breakpoint. It leaves the breakpoints in order
and works with either row-major or `column_major` storage. Mirroring the
display also reverses the displayed Y axis. The proposal interface describes
contiguous cells and separate axes. It has no stride, transpose or display
mirror fields.

A detector can propose a two-column map with three rows stored in reverse order.

```json
{
  "name": "Reversed rows",
  "address": 32,
  "columns": 2,
  "rows": 3,
  "storage": "u16HiLo",
  "y_axis": { "address": 16, "storage": "u16HiLo" },
  "rows_reversed": true
}
```

To reproduce it, start with a 64-byte zero-filled file. Write
`03 E8 07 D0 0B B8` at byte offset `0x10` and
`00 32 00 33 00 1E 00 1F 00 0A 00 0B` at `0x20`. All numbers are
unsigned 16-bit big-endian values. The expected display is

| Y | Values | File offsets |
|---|---|---|
| 1000 | 10, 11 | `0x28`, `0x2A` |
| 2000 | 30, 31 | `0x24`, `0x26` |
| 3000 | 50, 51 | `0x20`, `0x22` |

Changing the top-right cell to 12 writes `00 0C` at `0x2A`. Undo restores
the original bytes. If you rescan and a matching definition has a different
stored row order, review the difference before changing the saved layout.

### Confidence of a proposed map (revision 7)

A detector can say how sure it is of each map it proposes. Add `confidence`
to the proposal: a whole number from 0 to 100. It is about the structure
only: that a map of this size and storage, with these axes, is stored at
this address. It says nothing about a name, a unit or a conversion. The
review of **Find maps** shows it as a percentage, for example "87%". A
proposal without it is shown as "unscored", as before. Whatever the figure,
the map stays potential until the user confirms it.

```json
{
  "name": "Table 16x12 at 01A2C0",
  "address": 107200,
  "columns": 16,
  "rows": 12,
  "storage": "u16HiLo",
  "confidence": 87
}
```

The scale is not the 0 to 1 of an identifier's answer. A value above 100 or
below 0, a fraction, or a number given as text is refused like any other bad
proposal: `propose_map` returns -1 and that map is not added.

In the [Rust SDK](../crates/le-ext-sdk) 0.0.3 the field is
`NewMap::confidence`, an `Option<u8>`. `NewMap::new` keeps its signature and
sets it to `None`. The SDK omits the field when it is `None`, so a plugin
that never sets it sends the same bytes as before. If constructing a
`NewMap` with a Rust struct literal, supply the new field explicitly.

An editor that provides revision 7 accepts the field whatever `revision` the
plugin declares. A plugin built earlier needs no rebuild and no new approval.
An older editor refuses every proposal that carries the field, so choose one
of these.

- Declare `revision = 7` in `plugin.toml`. An older editor then refuses the
  plugin before it runs and names both revisions.
- Keep a lower `revision` and set the field only when the context's
  `revision` is 7 or more. The plugin then runs on both.

```rust
let mut map = NewMap::new("Table 16x12 at 01A2C0", 0x1A2C0, 16, 12, Storage::U16HiLo);
if ctx.revision >= 7 {
    map.confidence = Some(87);
}
propose_map(&map)?;
```

## The examples

The source ZIP includes the SDK and the source for `le-plugin`. Follow
[Create and test a plugin](#create-and-test-a-plugin) to generate a small
project locally and try its `hello` command without installing a package.

The full development checkout also has a separate workspace under
`crates/le-ext-sdk/examples`. Its nine examples exercise the host in tests.
The release ZIP omits that workspace. To try the detector from the checkout
after building `le-plugin` and installing the WebAssembly target, run

```sh
target/debug/le-plugin build crates/le-ext-sdk/examples/ff-runs
target/debug/le-plugin test crates/le-ext-sdk/examples/ff-runs find sample.bin min=32
```

Supply your own `sample.bin`. The detector looks for runs of more than 32
consecutive `0xFF` bytes and proposes a map for each of the first 1,000 runs.

The `map-finder` example is a fuller detector. Its command `find` looks for
tables and curves that are stored with their own sizes: a table as two counts,
an X axis, a Y axis and the values, a curve as one count, an axis and the
values, each all 8 bit or all 16 bit in one byte order. It proposes each find
with its axes and a confidence, names it by shape and place only
(`Table 16x12 at 01A2C0`) and gives no unit or scaling. Its settings choose the
byte order, the cell sizes, whether a 16-bit record may start at an odd
address, the lowest confidence and the most maps. More than 32 MiB in one run
is searched for 16-bit records only. A file too dense to search within the limits
ends in an error instead of part of a list; a selection may return what was
found up to there. Its sources also hold the made-up test images it is
measured on.

## Providers

The editor keeps one registry of what can be asked for: checksum methods,
identifiers, file converters, map converters and map detectors. Each entry has a
provider id, a name, a version, the contract it speaks and where it came from.
There are two ways in, and the registry treats them alike:

- a **sandboxed plugin** (above): a service of an enabled, unchanged plugin is
  registered under the id `plugin-id/service-id`, and is called through the host
  with all the limits and refusals described here; and
- a **compiled-in extension** (an `Extension` of the editor's `le-services`
  crate, built into a closed or open build of the editor, not a plugin): it adds
  its own with `Extension::provide`. A native extension is trusted code and is
  not sandboxed; the editor does stop using one for the rest of the run if it
  panics.

The registry is rebuilt when plugins are scanned, checked, enabled or disabled
and when an extension stops. Later kinds of service are added the way these
were, as a new `kind` with its own contract number.

### Where the editor uses each service

The editor selects eligible providers by service kind. It skips providers
that are unavailable or waiting for configuration or sign-in. One provider's
sign-in requirements do not block other providers. The Plugins window lists, for each plugin
and for the running extension, the services it provides (kind, contract,
state and where the editor uses it), the services that were left out and why,
and, under "Providers", every provider of every kind with its state.

| Kind | Where the editor uses it | What happens |
|---|---|---|
| Checksum method (`checksum`) | Checksums window | The algorithm list shows the built-in algorithms and then every ready method as "method name — from plugin NAME VERSION" (or "from extension NAME VERSION"); the id of a plugin's method is `plugin id/service id`. Verify and Correct call the method on another thread, so a slow plugin does not freeze the window (a plugin call is limited to 5 seconds); a correction is written through the hex view's edit history as one undo step, only if the file did not change while it was worked out, and only the writes `corrects` allows (inside the file). A method that fails gives that block an error with the provider's message and writes nothing. A block whose method is missing, disabled, changed, incompatible or not ready is shown as "cannot be checked" with the exact reason, counts as unknown and never as passing, and the Export dialog names it (the export is not blocked: the existing confirmation that checksums are not checked still has to be ticked). An export records, in its receipt, the provider (name, version, plugin hash or extension, contract) of each such block. |
| File converter (`file-convert`) | New project, Import file…, Versions and drops | The user chooses a ready converter and reviews the images. WinOLS `.ols` imports use the native project extension. |
| Map definition converter (`map-convert`) | Maps → Import map list…, File → Import definition… and file drops | Native LTDef stays local. For other formats, ready converters can recognise the selected file by its basename and first 4 KiB. The user chooses a converter and target memory. The editor validates the returned LTDef, records the provider and previews a read-only pack under Imported maps. |
| ECU identifier (`identify`) | Identification | With no online identification (no account extension, or it cannot answer) the ready identifiers are asked on another thread when a project that was never identified is opened, and when the user chooses "File: Identify the ECU with a plugin or extension" in the command palette. The answer with the highest confidence is kept (a tie goes to the first registered), shown with its provider and notes, and saved in `identity.json` marked with the provider. With no identifier of any kind the editor says nothing about identification; with one that needs signing in or configuring, it says so. |
| Map detector (`detect`) | **Find maps** | Ready detectors participate in the shared review. See [Detecting maps](#detecting-maps). |

A call that ends in an error or a panic (the editor catches a native provider's
panic) shows the provider's name and message and changes nothing.

## Versions and compatibility

Three numbers, with one meaning each:

| Number | Today | Meaning |
|---|---|---|
| **Interface** | 1 | The generation of the whole API. The import module is named after it (`lt_ext_v1`). A plugin is only ever run against the interface it was built for. A breaking change is a new interface, which sits beside the old one rather than replacing it where that can be done. |
| **Revision** | 7 | Additive changes within an interface. Revision 3 added services and `input.read`. Revision 4 added settings, network access, sign-in, installation and machine identifiers and provider states. These features imply a minimum revision of 4. Revision 5 added `rows_reversed` to map proposals. Revision 6 added optional tool ribbons, account delivery and editor-managed connections. Revision 7 added the optional `confidence` of a map proposal. A plugin declares its lowest required `revision` in `plugin.toml` (default 1). |
| **Contract** | 1 for each kind | The meaning of one kind of service: its ops, `args` and answers. Declared per service (`contract`, default 1). One kind can move on without the others. |

What the editor provides is a table:

| Interface | Import module | Revisions served | Checksum | Identify | File convert | Map convert | Detect |
|---|---|---|---|---|---|---|---|
| 1 | `lt_ext_v1` | 1 to 7 | 1 | 1 | 1 | 1 | 1 |

Before anything runs, the editor reaches one verdict on a plugin and on each of
its services:

- **Fine** (the plugin asks for exactly what is provided) or **fine, older**
  (a lower revision or contract that is still served; a note is shown, nothing is
  wrong).
- **Needs a newer editor**: the plugin needs a higher revision or contract than the
  editor has, for example `revision = 99`. Nothing of it runs, and the message
  gives both numbers and says to get a newer LlandowEditor or a build of the plugin
  for an older revision. For a service with a contract the editor does not serve,
  only that service is left out.
- **Not served any more**: a lower contract or interface that the editor has dropped.
- **Invalid**: the manifest contradicts itself (for example a service without the
  capability it needs).

`min_editor` in `plugin.toml` is only a note: when the editor is older than the
version named, the Plugins window says the author tested with a newer one. It
never stops a plugin.

What is promised:

- A revision only adds. A plugin built for revision N runs on every editor that
  provides N or more. Unchanged plugins retain complete approvals. An older
  partial approval requires a fresh review.
- A contract number is bumped only when the meaning of a kind changes; the editor
  serves the old contract beside the new one for as long as it says (see the table).
- A plugin built for another interface is refused, with a message that names both
  interfaces, and is never run against the wrong one.
- Nothing is promised about editor versions: use `revision` and `contract`.

## Where the host stops a plugin

- A plugin runs only after the user approves all required permissions with
  **Enable**. Choosing **Disable** stops further calls. A missing or partial
  approval blocks the entire plugin. Checking a plugin runs none of its code.
  The host refuses undeclared imports and any imports outside `lt_ext_v1`,
  including WASI.
- There is no file, clock, process or environment access. The one way out is
  `http_request`, with `net`, to the declared hosts, under the eleven rules in
  "The network"; the editor, not the plugin, resolves names, verifies certificates
  and decides the address. The only thing that can change where a request goes is
  a transport given to the host in code, which exists only in tests (the
  `test-net` feature) and cannot be reached from a manifest, a setting or a file.
- Commands, services and downloads wait for required settings and sign-in.
  Account setup and session management remain available for an enabled plugin.
- The WebAssembly feature set is pinned in the host rather than left to the
  engine's defaults. Allowed: the core language with multi-value, bulk memory,
  reference types, sign extension, non-trapping float conversions, fixed-width SIMD,
  extended constants and mutable globals (what the Rust `wasm32-unknown-unknown`
  target produces). Off, so that a module needing them is refused at load: threads
  and shared memory, relaxed SIMD, 64-bit memory, multiple memories, garbage
  collection, function references, exceptions, tail calls, stack switching, wide
  arithmetic and custom page sizes.
- A module over 16 MiB is refused before it is read in full.
- Approval is pinned to the combined SHA-256 of `plugin.toml` and the `.wasm`.
  Changing either file requires a new review, including when the author adds
  a host, setting or capability.
- A session and secret settings are given only to the plugin they belong to.
- A plugin built for another interface version is refused before it runs, three
  ways: `interface` in `plugin.toml`, the import module name and the
  `lt_ext_version` export.
- Per-call limits apply (see above); a trap or a limit ends that call only.
- A service's answer is checked against its contract before the editor uses it,
  and is never applied to the file without the user seeing it.
