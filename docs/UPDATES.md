# Automatic updates

Release builds check [the release list](https://llandoweditor.tuning.wales/updates/)
once when the desktop opens. The check is always made: there is no setting that
turns it off, and a choice to turn it off saved by an earlier build is ignored.
It is independent of feedback, reporting and sign-in.

On Windows the editor is an installed program. The download is the editor
itself. Opened from anywhere else, it copies itself to
`%LOCALAPPDATA%\Programs\LlandowEditor`, adds **LlandowEditor** to the Start
menu, the desktop and **Installed apps** and starts the installed copy. It then
removes the downloaded file if that file is in your Downloads folder or on your
Desktop. A file kept anywhere else, such as on a USB stick or a network share,
is left in place. It needs no administrator rights. A copy saved by an earlier
release installs itself the same way after its next update, and is removed only
from those two folders. When a newer download is run while the editor is open,
a message says that the new version is installed and starts the next time the
editor is opened. An
installed editor that is the same version or newer is kept. To remove the
editor, use **Installed apps** in Windows. Projects and settings stay.
Removal deletes only the files the editor put in its folder (the program, the
previous image and staged downloads) and then the folder if nothing else is in
it. The shortcuts start the editor in your Documents folder. While an editor
window is open, removal asks for it to be closed and removes nothing.
A test or release check that has to run a build where it lies sets the
environment variable `LLANDOW_EDITOR_IN_PLACE`; nothing is installed then.

The editor never opens as an older version than the published one. Before
anything opens, the launch reads the release list. When it names a newer editor,
a small status window says so while the launch downloads it, replaces the
executable, removes the previous one and starts the new version with the same
arguments. If that newer editor cannot be installed, a message says why
and the editor does not open. When the release list cannot be read, for example
offline, there is nothing to compare with and the editor opens as it is.

On Windows the installed editor gets a second name, `LlandowEditor.exe.llandow-previous`,
and the new one is then renamed over the installed name. There is no moment
without an installed editor, and an update that is stopped anywhere leaves the
old or the new one, whole. On a drive that cannot give a file a second name
the old editor is moved aside before the new one is moved in: a power failure in
the short moment between the two leaves only the second name, and the download
has to be opened again. While another program, such as a virus scanner, keeps
the new or the installed editor open, the update waits up to 12 seconds for it.
The first installation waits the same way.
An editor window left open since before the last update can hold the previous
image. The next update is then refused, and says to close that window.

A release file has no limit on how long the whole download takes, so a slow
link still finishes it. It is given up when the site does not start sending
within 30 seconds, is silent for 30 seconds, or brings less than 256 KiB in a
minute, or when the end of the transfer does not follow within a minute of its
last byte. The status window shows how far the download is, on Windows. A signed
list has 10 seconds in all, from the request to its last byte.

The rest of the check runs in the background, apart from the short wait for the extension
list described under [Independent extension discovery](#independent-extension-discovery). No project, machine identifier, account
token or inventory is uploaded. A request for a particular file identifies the
download to the site. Check General for the result. The updater never closes
a project or asks for elevated access itself.

## Behind a proxy

**Preferences → General → Network** chooses the proxy for the editor's own requests: the update check, its
downloads, and the crash and usage reports you chose to send.

| Choice | What it does |
|---|---|
| **Use the system setting** (the default) | Reads the `HTTPS_PROXY` (or `ALL_PROXY`) variable with `NO_PROXY`. On Windows it then reads the proxy server and its exceptions in the Windows proxy settings. |
| **No proxy** | Always connects directly. |
| **This proxy:** | One address, written as `http://host:port`. |

**Test** asks the update site for its list of releases, as the update check does, and says what happened.

Before this choice existed the editor always connected directly. With the default, a computer that has a
system proxy set now sends these requests through it.

- Only a plain HTTP proxy that tunnels HTTPS with `CONNECT` can be used. An HTTPS or SOCKS proxy is refused
  with the reason.
- A proxy configuration script (PAC) and automatic detection (WPAD) cannot be read.
- No user name or password is kept or sent. An address typed with one is refused. One found in the system
  setting is left out.
- A proxy that inspects HTTPS with a certificate of its own cannot work: the editor trusts only the
  certificate authorities built into it.
- A system setting that cannot be used leaves the request going directly. A proxy you typed that cannot be
  used stops the request: the editor does not go round the proxy you asked for.
- A plugin's requests and an extension's own connections do not use this proxy.

The choice is the `proxy` key of `settings.json` (see [PROJECT-FORMAT.md](PROJECT-FORMAT.md#settings-keys)).
It belongs to the computer and is not part of an exported settings file. Code: `crates/le-app/src/proxy.rs`.

## After an update

The first start of a newer version shows a notice that names the version, with a **What's new** button.
**Help → What's new** shows the same list at any time: the sections of `CHANGELOG.md` for released versions,
which is built into the program. A build whose change log has no released section shows no notes.

## What gets installed

| Installation | Release format | Behaviour |
| --- | --- | --- |
| Windows editor | `exe` | Installs itself for the Windows user on first run. At launch, replaces the installed executable and starts the new build, which removes the previous image. |
| Windows installer | `msi` | Downloads during startup and starts Windows Installer after a clean exit. Windows may ask for permission. No forced reboot. |
| macOS app bundle | `dmg` | Checks the bundle identity, version and signing team before exchanging the app on a writable volume. Restart to use it. |
| Linux AppImage | `appimage` | At launch, replaces the writable AppImage, retaining its executable permissions, and starts it. |
| Portable Linux or macOS binary | `bin` | At launch, replaces the executable on disk and starts it. |
| System Linux package | System package manager | The editor leaves the distribution's installation in place. |

Portable releases replace only the editor. Use a full installer or bundle when
shipping changes to the separate analyser and MCP executables.
The editor can download a publisher-signed binary extension separately on
startup. The signed record binds that extension to the exact Windows x64
editor executable. The editor checks the file again before loading it,
including offline. The signed account extension is enabled by default. Each
launch asks you to sign in or choose **Disable extension** (Alt+D) to work
offline. Disabling it takes effect immediately on this screen and persists
across updates. You can enable it again in **Workspace → Plugins**. Downloading
the binary does not sign you in or authorise file uploads.
A known older connection descriptor
can migrate with its provider. Removed connections stay removed.

Only installed, uniquely identified WebAssembly packages whose exact archive
hash is on the publisher's list of previous versions are eligible. The host
validates the new package against its ID, version, compatibility and previous
installation before replacing it. It rescans the folder. Review the new
permissions in **Workspace → Plugins** and choose **Enable** to run the changed
package. Development folders, unrelated packages with the same ID and
uninstalled plugins are left alone.

## Publish an editor release

The editor publisher accepts the open editor only. It has no command for
publishing plugins or extensions. It creates a ZIP containing source code,
the SDK library, licences and build instructions. The example workspace,
separately developed packages, signing material and Git history are omitted.

### 1. Review the source

Use Python 3.11 or later, Git, the Rust toolchain in [BUILDING.md](BUILDING.md)
and the MSVC tools on the Windows x64 build machine. Install `cryptography`
and `pywin32` for local signing. On the first scan the checker downloads a
pinned Gitleaks release and verifies the archive hash. Files are scanned locally.
An unavailable scanner or checksum failure stops the release.

Set `git config --local core.hooksPath .githooks` for a new checkout. Check the
staged changes, including each new path, and maintain the sorted repository
inventory in `tools/source-files.txt` with one relative path per line. The
commit hook examines the index. The push hook checks the outgoing history.
Older commits can expose material even after it has been removed from the
latest revision. Never push unreviewed history to a public remote.

Review staged and unstaged changes, untracked files, comments, documentation,
tests, build scripts, dependencies, resources and new service addresses. Keep
copyright notices and the public verification key. Reject credentials,
private addresses, internal providers, generated authorship notes and
unrelated data. The scanner can find known patterns but cannot determine who
wrote an ordinary comment. Human review remains necessary.

### 2. Build and test

The release number must increase. The example below uses version 0.0.2.
Run these commands from the open checkout.

```powershell
python -B -m unittest tools.test_release_scan tools.test_check_public tools.test_publish_update
python -B tools/release_source.py
cargo test --locked -p le-app --lib
python -B tools/release_source.py --version 0.0.2 --build
```

The build runs in a temporary extraction of the checked public ZIP with
`--locked --release -p le-app --bin llandoweditor`. Inspect the resulting
executable in `target/public/release`. The local build receipt records the
version, EXE and ZIP hashes and input hashes. It is never published. Keep
the adjacent source ZIP with the EXE until publication. Only this checked
snapshot can ship. Rebuild to include any later edits.

### 3. Check, publish and verify

Keep the private signing key outside the checkout and server. Use the existing
publisher account and mounted release directory. The check command reads the
current signed catalogue and scans the proposed downloads. It makes no public
changes. Use the second command only for an approved release.

```powershell
$publish = @('-B', 'tools/publish_update.py', '--key', $key,
             '--public', 'packaging/update-public-key.hex', '--updates', $updates)
$release = @('editor', '--edition', 'open', '--target', 'windows-x86_64',
             '--format', 'exe', '--catalogue-only', '--version', '0.0.2',
             'target/public/release/llandoweditor.exe')
python @publish --check-only @release
python @publish @release
```

The publisher scans the actual executable and decompressed ZIP members,
including generated licence texts. It checks the build receipt and public
key before writing either download. The signed entry includes the source
hash, executable hash and file size. The publisher verifies uploaded bytes
before switching [latest.json](https://llandoweditor.tuning.wales/updates/latest.json).
Check the public signature using the embedded key, download both files over
HTTPS and compare both hashes. A catalogue-only EXE has no Windows code
signature. Windows can warn about or block it.

Stop on any finding. Investigate the path and line locally without posting
the matched text. Remove the material, replace exposed credentials and repeat
the checks. Never suppress a real finding. Correct a published release with
a higher version and verify the new downloads before retiring old files.
If a publish was interrupted, confirm no publisher is active before removing
its unfinished `.publishing` directory.

## Independent extension discovery

On every start, the Windows x64 editor also checks
`/updates/extensions/list.json`. A missing list or no compatible entry
leaves the editor available offline. An independent publisher can provide
a signed envelope with a schema 2 payload and an `extensions` array. Each
entry includes `id`, `target`, `editor_version`, `editor_sha256`, `version`,
`sha256`, `size` and the same site's HTTPS URL ending in
`/updates/extensions/files/<sha256>.dll`. The `id` is the extension's own
identifier, 1 to 64 lower-case letters, digits and hyphens. A list can hold
several extensions for one editor build, one entry for each `id`.

The editor downloads every entry whose host hash and version match it
exactly, in the order of the list, so the publisher adds an extension by
adding an entry and chooses which arrives first. It verifies the signed list
and each binary before loading, including from the offline cache, and loads
an extension only when its reported identifier and version equal the entry's.
One that fails its checks is left out and the others still load.

The list is fetched before the extensions are loaded, so a build published
since the last run is the one this launch uses. Opening the editor waits up to
2 seconds for the list, and up to 20 seconds more when the list names a build
that has to be downloaded. A site that is slower than that, or cannot be
reached, is not waited for: the cached builds load, the check carries on in
the background, and a newer build then takes effect at the next launch.

An extension that an accepted list does not name for this editor is withdrawn
from it. Each editor build keeps the highest version it accepted of each
extension in `accepted-versions.json` (in the `extensions` folder), under the SHA-256 of its
executable. A list offering this build a lower version, or a withdrawn version
again, is ignored as a whole, including anything else it changes, and a cached
build those versions rule out is not loaded. So a publisher always raises the
number for the same editor build. Another editor build, such as the next release,
starts without kept versions. A stale signed
list from before an extension this editor has accepted was published cannot be
told from a withdrawal: it drops the extension, which then returns to this
editor build only with a higher version. When the kept versions cannot be
written, the accepted list still takes effect, the check reports the failure,
and only that list then limits what the next one may offer. The native interface
requires identical Rust ABI and shared types built together. This is a
trusted publisher channel, separate from the sandboxed plugin SDK.

Editors before 0.0.5 read `/updates/extensions/latest.json` instead: schema 1,
the same entries without `id`, and one extension for each editor build.

## Release trust

The envelope has a UTF-8 JSON string called `payload` and a hex Ed25519
`signature` over its exact bytes. The editor embeds
[the public key](../packaging/update-public-key.hex). Schema 1 contains
`editors` and `plugins` arrays. Files use the exact HTTPS path
`/updates/files/<sha256>.<format>` and a signed byte count. The editor
rejects redirects, duplicate entries and mismatched files. It limits the
list to 256 KiB, editor downloads to 512 MiB and plugins to the package limit.
Strict version increases prevent downgrades. An unavailable or stale feed
can delay an update.

For a **new, independent deployment** only, run the publisher's `init`
command with new key and pin paths, then `empty` for the initial signed
list. Windows keys use account-bound DPAPI by default. The `init --pem`
option creates a passphrase-encrypted key. Replacing the public key requires
a trusted transition build and matching website verifier. Keep a recoverable
signing key under the publisher's control.

## Checks

```sh
python -B -m unittest tools.test_publish_update
cargo test --locked -p le-ext --lib package::updates
cargo test --locked -p le-app --lib -- updates:: updates_default_on startup_preferences_and_account services::plugins::tests::connections
cargo test --locked -p le-app --lib updates::tests::live_catalogue -- --ignored
```

The final check reads the public catalogue and verifies the embedded key.
It does not install any release.
