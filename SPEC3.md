# LlandowEditor — Specification v0.3 (planning specification)

Llandow Tuning · 9 December 2026 · Planning specification; supersedes the earlier v0.1 and v0.2 drafts.

> **Status note (12 December 2026).** This is the planning specification the editor was built from.
> Requirement IDs (`HEX-3`, `MAP-2`, …) are cited in code comments. Several parts describe the
> original plan. The open editor starts without signing in. The launch authorisation and
> registration flows (section 2) describe a possible service provider integration.
> Online features depend on the providers available in each installation.
> Release builds check for [signed updates](docs/UPDATES.md) on startup by default.
> Reports under **Help → Send feedback** and network access by plugins remain opt-in.
> Appendix B (the plugin interface) is current. The file format
> specifications in `spec/` are the authority for `.ltdef` and `.ltproj`.

Companion documents (the server contract, the build plan, research notes and the command-engine
proposal) are not part of this repository.

Requirements carry IDs (`AUTH-1`, `HEX-3`, …) so the build plan and acceptance tests can cite
them. Milestone tags: **[A]** alpha, **[R1]** first public release, **[L]** later (§14).

---

## 0. Owner decisions recorded on 9 December 2026

These settle the conflicts between v0.1 and v0.2. Where older text disagrees, this table wins.

| # | Decision | Replaces |
|---|---|---|
| D1 | **Every launch checks authorisation with our webservice.** | v0.1 "editor is never blocked by connectivity"; v0.2 "offline after one-time registration" |
| D2 | **If the launch check cannot reach the webservice, the editor refuses to open.** No grace period, no offline receipt. | v0.2 offline registration receipt |
| D3 | **The potential-map scanner is a webservice.** No local scanner in the client's core. A map detector plugin (EXT-3) may scan the file on the user's computer. | v0.1 "run candidate scanning locally"; v0.2 "offline scanner in the alpha" |
| D4 | **Importing a binary automatically identifies it through the webservice.** | v0.2 "ask permission before each upload" |
| D5 | **An import interrupted by a lost connection is queued and sent on reconnect.** (Narrowed by D9: a locked editor cannot start a new import.) | v0.2 "reconnection alone sends nothing" |
| D10 | **The server may keep a copy of binaries uploaded for identification and scanning.** The provider sets its own retention policy. |  v0.1 recommendation (b) "nothing persisted"; v0.2 "no durable copy" |
| D11 | **Imports of foreign definition formats (KP, XDF, A2L, OLS and the like) are done by the webservice.** The client has no local parsers for them, **except the WinOLS CSV map list, which the client reads itself (owner, 10 Dec 2026)**. | v0.2 "local WinOLS CSV migration" and "documented local A2L/XDF subset" |
| D12 | **The map scan runs automatically after every import**, so the app understands what is in the file. | v0.1 "scan on request" |
| D13 | **The plugin system is built in from the start**, because it shapes the core design. MCP support is delivered as an extension on the same interface, not as separate core machinery. | v0.1 "Phase 3"; v0.2 "last milestone" |
| D9 | **The open editor checks the webservice once a minute and locks after 5 minutes without a successful check**, until authorisation is confirmed again. Shorter drops are tolerated. | v0.1/v0.2 "editing continues offline" |
| D6 | **Free, closed source, light checks.** Signed builds; no commercial packer. | v0.1 §9 full hardening; v0.2 open licence question |
| D7 | **"As Original" is kept, WinOLS-style.** The original is whichever file the user sets. | v0.2 removal of "As Original" |
| D8 | No ECU read/write hardware, no reseller/credits system, no emissions-defeat automation. Permanent. | (unchanged) |
| D14 | **An LTN source says which of its channels matter most, and the editor shows those first.** From version 1.1, the LTN protocol lets a publisher give each channel an optional display priority, so that every receiving device knows which channels to show. The editor uses the published priority as its default, for example for the live read-outs. The user, or a map definition, can still choose differently inside the editor. The editor is a client only and never changes what a source publishes. The LTN protocol reference is the LTN Protocol v1 project (§11.5). Spec only for now; no client code is scheduled before L3. | v0.1 §5.12 open question on the LTN source; the first D14 wording of the same day, which made priority an editor-side choice only and kept it out of the LTN stream |

Choices I made while merging, which the owner has not explicitly confirmed, are listed in §16.

---

## 1. Product

LlandowEditor is a free ECU calibration workstation for Windows, macOS and Linux, built
around a fast hex editor. It is a **WinOLS replacement**: the tuner works on the raw binary,
defines maps by address, geometry and scaling, and uses our webservices to identify the binary
and to find and name maps. It is not a driver-based tool (ECM Titanium, Swiftec): any binary
can be edited with hand-defined maps, with no pre-made definition required.

- **Free** means every desktop workflow here costs nothing for individuals and shops. A free
  provider account and a registered installation are required for the proposed service (§2).
- **Local projects.** The binary and all work live in a user-chosen local folder in our own
  published format (§4). The server does not hold the project (maps, versions tree, notes,
  vehicle or customer details), but it may keep the binaries uploaded for identification and scanning (D10).
- **Online by design.** The app needs our webservice to start (D1, D2), to stay unlocked (D9),
  to identify a binary (D4) and to scan for maps (D3). Editing, comparing, versioning and
  exporting are computed locally, but only while the session is authorised.
- **New codebase.** No reuse of the web LTEditor client code; reuse of the platform's services
  through the desktop gateway.

Two jobs define the product:

1. **Open an unknown binary**, have it identified, find or define a map, edit it in
   engineering units, compare with another project and export the result.
2. **Switch from WinOLS with a library of past work**: given an original, a modified binary and
   an exported map list, rebuild a useful project and reuse selected work on another software
   revision.

**Permanent boundaries (D8).** No ECU/EPROM reading, programming or flashing hardware; no
diagnostic acquisition or ECU simulation; no reseller billing or credits; no packaged
emissions-defeat automation (no DPF/EGR/SCR/AdBlue "delete" patches, scripts or plugin packs).
A future live-data overlay only displays samples produced elsewhere.

---

## 2. Registration and launch authorisation

The server side of this section is specified in the server contract §3.

### 2.1 Register a new machine (once per installation)

- **AUTH-1 [A]** On first launch, show **Register this machine** before anything else. The
  tuner signs in to the provider in the system browser (OIDC authorisation code + PKCE). The
  gateway emails a one-time code to the account's verified address. An existing browser sign-in
  still requires the code.
- **AUTH-2 [A]** Show the masked destination, a paste-friendly code field, the expiry time and
  **Resend code**. A wrong or expired code leaves registration pending. Codes never appear in
  logs.
- **AUTH-3 [A]** The installation generates its own key pair. The private key is kept in the OS
  credential store (Windows Credential Manager, macOS Keychain, Linux Secret Service), never in
  a project folder or a shareable pack. The server records the public key against the account.
- **AUTH-4 [A]** The registration notice states plainly that imported binaries are
  fingerprinted and uploaded for identification and map scanning (D3, D4), **that the
  provider may keep a copy (D10)**, and that the app must reach the service
  each time it starts and while it runs (D1, D9). The user accepts this to register, and the
  server records which revision of the notice was accepted, by which account and
  installation, and when. The same statement is in the published terms and privacy notice.
- **AUTH-4a [A]** The terms explain that the provider receives the imported binary,
  performs automated ECU identification and map scanning, and may keep a copy.
  Final wording requires review (§16 item 13).
- **AUTH-5 [A]** A second machine, or a reinstall that lost its key, registers again.

### 2.2 Launch check (every start)

- **AUTH-10 [A]** On every launch, before any project opens, the app proves its installation
  key and account to the gateway and receives a status.
- **AUTH-11 [A]** Only `authorised` opens the editor. Every other outcome keeps it closed and
  shows the reason:

| Outcome | What the user sees |
|---|---|
| `authorised` | Editor opens. |
| `registration_required` | The registration flow (§2.1). |
| `sign_in_required` (refresh token expired or revoked) | Browser sign-in, then the check repeats. No new email code if the installation is still registered. |
| `revoked` (installation or account) | A plain message and a link to the account page. |
| `update_required` (build retired) | A message with the download link. |
| No response, timeout or server error | "Cannot reach the service" with **Retry**. The editor does not open (D2). |

- **AUTH-12 [A]** There is no grace period, cached approval or offline receipt. Nothing local
  can substitute for the server's answer.
- **AUTH-13 [A]** The check must be fast: target under 1 s on a normal connection, with a
  visible progress state and automatic retry with backoff while the dialog is open.
- **AUTH-14 [A]** A failed check never locks, alters or deletes a project. The project folder
  stays readable as plain files.
- **AUTH-15 [A]** The server's answer to the launch check is **read-only**, so a standby web
  server can answer it. Server availability is now product availability; the contract must
  state an availability target.

### 2.3 Session heartbeat and lock (D9)

- **AUTH-20 [A]** While the editor is open it confirms its session with the gateway at an
  **once a minute** (owner decision).
- **AUTH-21 [A]** A short drop is tolerated: the editor keeps working and shows a small
  "reconnecting" indicator. It **locks after 5 minutes without a successful confirmation**
  (owner decision). A `revoked` or `update_required` answer locks at once.
- **AUTH-22 [A]** **Locked** means a full-window overlay: no viewing, editing, saving, export,
  clipboard copy, MCP or plugin activity. The reason and a **Retry** button are shown.
- **AUTH-23 [A]** Locking loses nothing. Every acknowledged edit is already in the working-copy
  journal (STO-2); open projects, windows and undo history stay in memory.
- **AUTH-24 [A]** The editor unlocks automatically as soon as a confirmation succeeds, in the
  same state it was locked in. If the session can no longer be renewed, the launch-check
  outcomes of AUTH-11 apply (sign in again, revoked, update required).
- **AUTH-25 [A]** Closing a locked app is always allowed and leaves the project consistent.
- **AUTH-26 [A]** Operating-system sleep/resume counts as one missed confirmation, not an
  immediate lock: the app confirms on resume before showing project content.

### 2.4 Honest limitation

A closed-source client check can be patched out by a determined attacker. The launch check
gives the owner revocation over honest installations and builds. What cannot be patched around
is that identification, map scanning, naming, library maps and definition conversion run on the
server and are only served to an authorised session.

---

## 3. Project, address and version model

### 3.1 Project and elements

- **PRJ-1 [A]** A **project** is a user-chosen folder holding the imported image data, the
  element and region layout, identity evidence, map packs, comments and version history.
- **ADR-1 [A]** A project has one or more **elements** (hardware memories such as a flash chip
  and an EEPROM). Each element is addressed from its own origin; two elements may both start at
  zero. Single-element projects are the common case.
- **ADR-2 [A]** **Elements own regions.** A region maps a logical (CPU) address range to a
  backing: image bytes at an offset, or none (RAM, I/O, unmapped gaps). Region kinds: Flash,
  Calibration, Code, Ram, CalRam, Eeprom, CpuInternal, Io, Other.
- **ADR-3 [A]** Every persistent reference (map, axis, comment, bookmark, symbol) carries the
  element ID and address space. Only image-backed storage is writable.
- **ADR-4 [A]** A **CPU profile** (for example TriCore, ST10, SPC56x, SH/RH850) supplies
  pointer width and default byte order, with per-field overrides. It comes from identification
  or user choice and is recorded with how it was obtained.
- **ADR-5 [R1]** Creating and importing ordered multi-element projects, an **All elements**
  combined view with labelled boundaries and a stable element order, and element-scoped map
  list, search, diff and export. The model in ADR-1 to ADR-3 is built in from the alpha; the
  alpha ships single-element projects.
- **ADR-6 [L]** RAM symbols as axis inputs and pointer targets (with A2L symbols, §7.4).

### 3.2 Versions and the original

- **VER-1 [A]** The **first import** of each element is stored once and never modified.
- **VER-2 [A]** A **version** is a named, immutable, branchable snapshot. Versions form a
  tree. Each stores same-length byte replacements against its parent, per element.
- **VER-3 [A]** **Length invariant.** Every version has the same element layout and the same
  byte length per element as the first import. The editor never inserts or deletes bytes. A
  file with a different layout opens as a separate project for aligned comparison (§8).
- **VER-4 [A]** A mutable **working copy** sits on top of one version. Edits go to the working
  copy and are journalled as they are made. **Save version** turns the working copy into a new
  version; the working copy survives a crash or restart.
- **VER-5 [A]** **Original (D7).** The project's original is a **marker** on one stored
  version, initially the first import. **As Original** moves the marker to any version. All
  default comparison, difference colouring, "N maps different" and the 8-bit sum comparison
  follow the marker.
- **VER-6 [A]** Moving the marker rewrites no stored data. Every version keeps its own bytes
  and SHA-256, and an earlier export can still be reproduced. The change is recorded with time
  and previous marker.
- **VER-7 [A]** Any version of any open project can also be picked as a temporary comparison
  reference without moving the marker.
- **VER-8 [A]** An incoming modified file can be imported as a version. Show its identity
  evidence, layout and changed ranges before admitting it.
- **VER-9 [A]** Version operations: create, branch, duplicate, rename/edit properties, delete,
  As Original. Deleting or archiving a version keeps any delta that other versions depend on.
- **VER-10 [L]** Swap, combine (union / subtract / intersect with conflict warnings), version
  folders.

### 3.3 Map definitions and packs

- **DEF-1 [A]** A **map** is a scalar, curve or table over image bytes, with optional axes.
  Definitions belong to the project; values come from the version being viewed.
- **DEF-2 [A]** Every map has a **stable ID** independent of its name and address, and belongs
  to exactly one **pack**.
- **DEF-3 [A]** A **pack** is a named, switchable layer of maps. It records origin, history,
  enabled state, order and folders. Origins: user, imported, library (server), scan (server),
  family detection (server).
- **DEF-4 [A]** Pack operations: create, rename, enable/disable, reorder, duplicate, merge,
  move or copy maps between packs, delete. Collisions are resolved in a preview. Overlap
  between maps is detected on actual occupied bits, including maps in disabled packs.
- **DEF-5 [A]** Server suggestions arrive as a **suggestion pack**. Promoting a suggestion
  copies it into a user pack. Accepted edits, promotions and dismissed candidates survive a
  rescan; unaccepted suggestions can be regenerated.
- **DEF-6 [A]** Map fields: name, ID, description, unit, element, start address, columns ×
  rows, organisation (row/column order, transpose, mirror), independent storage type, byte
  order and signedness for X, Y and values, cell and row stride, conversion (factor + offset or
  formula), precision, bounds, number-to-text table, folder, comment.
- **DEF-7 [A]** Axis sources: auto-enumerated, read from memory, fixed values, shared, embedded
  in the row (a row's Y breakpoint followed by its data). A shared axis is defined once so
  every dependent map can be found.
- **DEF-8 [A]** Packed fields: storage word, bit offset and width.
- **DEF-9 [R1]** An immutable snapshot of the definitions used for an export is kept with the
  export receipt, so later scaling changes cannot reinterpret it.

### 3.4 Storage guarantees

- **STO-1 [A]** Related files are committed as one transaction: the manifest is published only
  after everything it references is durable (temp file + rename).
- **STO-2 [A]** The working-copy journal lives outside the disposable cache. After a crash the
  last acknowledged edit is recovered.
- **STO-3 [A]** Deltas are sorted, non-overlapping ranges with expected before-bytes and the
  rebuilt SHA-256. Checkpoints bound rebuild cost (a full copy when a chain exceeds 16 hops or
  a delta exceeds about 25% of the element).
- **STO-4 [A]** Deleting the cache loses nothing. Each cache entry records the inputs it was
  derived from and is ignored when they no longer match.
- **STO-5 [A]** One writer per project. A second instance opens read-only. External changes to
  project files are detected and reported, never silently overwritten.
- **STO-6 [A]** Every JSON file has a `schemaVersion`. Migration is forward-only, runs on open,
  is interruption-safe and writes a backup first. A project with a newer schema than the app
  understands opens no writer.
  *Note, 2026-12-22: on the owner's instruction, support for older schemas was removed, and the
  migration with it. The app converts nothing. Of each file it reads the current schema, and an older
  one only where that is the current shape with something left out; it writes the current one and
  refuses the rest with a message.*
- **STO-7 [A]** One size limit: 64 MiB per element, matching the service upload limit.

---

## 4. Project folder format

A project is a folder whose name ends `.ltproj`. Everything except image bytes is readable
JSON. A zipped **`.ltpack`** is the exchange form of a project; a **definition pack** carries
maps and axes without any ROM bytes.

```
<name>.ltproj/
  project.json          manifest: schemaVersion, projectId, elements and regions, CPU profile,
                        properties, settings
  summary.json          small denormalised row for the project browser (§11.2)
  identity.json         identification result, evidence, when and how obtained
  elements/
    <elementId>.bin     first import of that element; never modified
  versions/
    versions.json       version tree, originalVersionId marker, per-version name, notes,
                        state, timestamps, per-element sha256
    <versionId>.delta.json    byte ranges changed against the parent, per element
    checkpoints/<versionId>/<elementId>.bin    full copies that bound rebuild cost
  working/
    journal             acknowledged edits not yet saved as a version
  packs/
    packs.json          pack order and enabled state
    <packId>.json       one durable pack: user, imported or promoted maps
  comments.json         address notes and markers
  exports/
    <exportId>.receipt.json   export receipt + definition snapshot (§10)
  attachments/          files linked to the project or a version
  .lteditor/            cache, safe to delete: rebuilt version bytes, suggestion packs,
                        content classification, lock file
```

Changes from v0.1: `summary.json` replaces "a summary block at the start of `project.json`"
(JSON has no guaranteed key order); suggestion packs are cache while accepted packs are
durable; the original is a marker in `versions.json`; the stale `potential.json` /
`library.json` references are gone.

- **FMT-1 [A]** Publish the project and pack formats with examples.
- **FMT-2 [R1]** `.ltpack` export and import, with a preview of what the archive contains (ROM
  bytes, vehicle/customer details, attachments) and a choice of what to include.

---

## 5. Hex editor

The centrepiece. The hex grid, address/value plot, overview bar and map tree share one cursor
and one byte selection.

- **HEX-1 [A]** Virtualised grid over the whole image in memory; only visible rows drawn.
- **HEX-2 [A]** **Shared data-view controls**, built once and used identically in the hex view
  and every map view, with per-window state: number base (binary/decimal/hex); data mode
  (8-bit, 16-bit HiLo, 16-bit LoHi, 32-bit, float32; signed/unsigned); and four display
  toggles (show original, difference, percentage, ignore factor/offset).
- **HEX-3 [A]** Addressing by file offset or logical address per the element's regions; the
  element and the image being shown (original or working) are always visible.
- **HEX-4 [A]** Configurable column count, origin shift by one cell, cursor cell as origin, so
  a table aligns to the left edge.
- **HEX-5 [A]** Per-view display correction (factor, offset, precision, unit).
- **HEX-6 [A]** Selection: consecutive, rectangle, rows, columns; extend, persist, save/load.
- **HEX-7 [A]** Editing: hex nibbles or value entry; set, add, percent and step over a
  selection; interpolate; round/limit; restore original.
- **HEX-8 [A]** **One chronological undo history per project**, unlimited, across hex and map
  edits. A hex edit followed by a map edit to the same byte undoes in reverse order from
  either view. (Replaces v0.1's "per-map undo".)
- **HEX-9 [A]** Difference display always on: changed cells marked by colour **and** a text or
  shape cue, tooltip with the original, next/previous difference, differences list.
- **HEX-10 [A]** Right pane: value bars or ASCII. Overview bar with content classification
  (code/data/empty, a visual hint only) and ticks for differences, search hits, maps, notes.
- **HEX-11 [A]** Navigation: go to offset / logical address / map name / note; next/previous
  map; follow pointer and back; numbered bookmarks `0`–`9`.
- **HEX-12 [A]** Find: text, byte patterns, nibble wildcards, alternatives, ranges, numeric
  tolerance; scope by element, image and inside/outside maps; find-and-replace; a result can
  become a marker or a map selection.
- **HEX-13 [A]** 2D plot of address against decoded value: wheel zoom, drag pan, click to
  select, synced with the cursor, map bands drawn in.
- **HEX-14 [A]** Copy/paste as tab-separated values, C array and hex.

---

## 6. Map editor

- **MAP-1 [A]** Map tree grouped by pack, with folders, drag between folders, and a filter
  syntax (text, size such as `16x16`, dimension, address, folder, negation).
- **MAP-2 [A]** **Define a map from a hex selection** with a live preview. Adjust alignment or
  dimensions and create the map whether or not the server has suggested anything there. Copy
  an existing map's properties to the next address for repeating layouts.
- **MAP-3 [A]** Views: value table, 2D curve or slice, rotatable 3D surface with reference
  overlay. Overlay several rows or columns on common axes to spot outliers.
- **MAP-4 [A]** All views support current, original, delta and percent. A percentage whose
  baseline is zero is shown as undefined.
- **MAP-5 [A]** Edits: set, step, add, multiply, percent, interpolate by physical axis values
  (endpoints fixed; extrapolation is a separate request), smooth, round, limit, restore.
- **MAP-6 [A]** **Scaled entry.** Preview the requested physical value, the representable
  value and the encoded bytes. Integer storage rounds to nearest, ties to even; overflow or
  clipping is reported before applying. A formula with no unique inverse is display-only.
- **MAP-7 [A]** Untouched cells keep their exact bit patterns, including padding, signed zero
  and float NaN payloads. Masked writes preserve neighbouring bit fields.
- **MAP-8 [A]** Editing a shared axis lists every affected map before applying.
- **MAP-9 [A]** Spreadsheet copy/paste with dimensions and units shown. Resampling to
  different breakpoints is an explicit operation.
- **MAP-10 [A]** Bulk operations, pack actions and transfers each commit as one undoable
  command.
- **MAP-11 [A]** Map properties dialog grouped as identity, storage, conversion, axes, in the
  order and wording a WinOLS user expects, with our own rendering and artwork. A two-point
  scaling wizard shows a third test value before applying.
- **MAP-12 [L]** Number-to-text tables with ranges, tooltips and colours; trim/offset map
  display; calculated and alternating index/value axes; reciprocal scaling; band blend;
  parallel-map search and opt-in synchronisation; multi-map edits from the list.

---

## 7. Online analysis

All of this runs on the server behind the gateway (the server contract §4).
Every result is a **proposal**: applying it is a local preview and an undoable edit, bound to
the target fingerprint and the current working revision so a late result cannot attach to the
wrong image.

### 7.1 Identification (D4)

- **ONL-1 [A]** Importing a binary — as a new project or as a version — automatically
  identifies it. The app sends the SHA-256 and length first, and uploads the bytes only when
  the service does not already know the file. No per-file prompt.
- **ONL-2 [A]** The result (maker, family, model, HW/SW/CAL IDs, optional processor, evidence
  with offsets, `matched` / `ambiguous` / `unknown`) fills the project properties and is saved
  in `identity.json`. Reopening a project does not re-identify unless asked.
- **ONL-3 [A]** An `unknown` or failed identification never blocks the import. The project is
  created with identity unknown and can be edited with hand-defined maps.
- **ONL-4 [A]** **The server may keep uploaded binaries (D10).** The client behaves the same
  either way and is never told whether a file was kept. A kept file is stored once by SHA-256
  with its length, the identification result, the uploading account and installation, and the
  upload time. A file the server already holds is recognised from its hash and not uploaded
  again. This applies to every import, including a modified file imported as a version.
- **ONL-5 [A]** The upload carries the element bytes only. Project properties, vehicle
  registration, customer details, map definitions, notes and file names are not sent.
- **ONL-6 [A]** No web-editor project is created for the user; the kept file is a server
  record, not something the user manages online.

### 7.2 Map finding and naming (D3)

- **ONL-10 [R1]** **Potential-map scan** is a server operation that **starts automatically
  after every import (D12)**, in the background and cancellable, reusing the element already
  uploaded for identification. It can also be re-run on request. The app receives candidates with start,
  shape, byte order, proposed axes and supporting observations.
- **ONL-11 [R1]** Confidence in a structure is shown separately from confidence in its name or
  units.
- **ONL-12 [R1]** **Family detection** and **library maps** (exact or compatible software
  match) arrive as separate suggestion packs, subject to the library owner's export rights.
- **ONL-13 [R1]** **Naming** of selected candidates, including uniquely relocated matches.
  Multiple plausible locations stay as alternatives for the user.
- **ONL-14 [R1]** Keyboard loop: next candidate, preview, adjust origin/columns, promote to a
  pack.
- **ONL-15 [R1]** The scan must cover a whole 64 MiB element or report exactly which ranges it
  inspected. (The existing 8 MiB and 32 MiB provider limits are a server gap; see §16.)

### 7.3 Definition conversion

- **ONL-20 [R1]** **Every foreign definition format is converted by the service (D11)** into
  a normalised pack with a loss report: XDF, A2L and generic CSV first. The WinOLS CSV map
  list is the exception: the client reads it locally (owner, 10 Dec 2026), with the same
  loss report and new-pack-or-update choice. The user lands the result as a new pack or merges it, with a preview. The client
  reads WinOLS CSV and LlandowEditor's native pack format locally.
- **ONL-21** A dropped KP goes through signed gateway conversion. The converter must qualify
  each revision separately and return the native pack, skipped maps and losses for preview.
  OLS remains a later format. KP conversion contract
- **ONL-22 [R1]** The capability list from the server says which formats are currently
  accepted; the import dialog offers only those.

### 7.4 Symbols

- **ONL-30 [L]** A2L MEASUREMENTs and shared AXIS_PTS are kept as a read-only symbol list;
  a symbol browser; symbols as axis inputs.

### 7.5 Connection lost during a session

- **ONL-40 [A]** If the connection drops after a successful launch, the editor **locks**
  (D9, §2.3) until authorisation is confirmed again.
- **ONL-41 [A]** An identification, scan or conversion that was in progress or waiting when
  the connection dropped is **queued and sent on reconnect** (D5), after the editor unlocks.
  Queued items are listed and can be cancelled. A new import cannot be started while locked.
- **ONL-43 [A]** A fault in one analysis service (identification, scan, conversion) while the
  gateway itself is reachable does not lock the editor: that feature shows "unavailable" and
  an affected import proceeds with identity pending.
- **ONL-42 [A]** Client self-limits below the edge rate limits; retries only safe failures
  with exponential backoff and jitter, honouring `Retry-After`; uses idempotency keys so a
  retry cannot double-apply.

---

## 8. Compare and reuse previous work

- **CMP-1 [A]** Several projects open at once. Any version of any open project can be the
  comparison reference for the hex diff, differences list, overview ticks and 2D plot.
- **CMP-2 [A]** Files of different lengths can be compared. The comparison carries a signed
  alignment offset (manual anchor, exact match, or suggested per-region offset). Repeated
  patterns produce alternatives for the user to resolve. Unmatched regions are shown.
- **CMP-3 [A]** Connected windows: cursors and plots scroll together at the offset.
- **CMP-4 [A]** Map-level compare across projects by stable ID, then name and structure, with
  absolute and percent differences.
- **CMP-5 [R1]** **Import Changes** assistant. Inputs: donor original, donor version,
  recipient original, recipient working state, shown by name and hash. Bring over definitions,
  values or both. Results are classed unique, ambiguous, incompatible or unmatched with their
  evidence. A name or a high global similarity score alone never transfers values.
- **CMP-6 [R1]** Transfer modes, in agreed engineering units:

| Mode | Recipient value |
|---|---|
| Absolute | Donor edited value |
| Difference | Recipient original + (donor edited − donor original) |
| Percent | Recipient original × (donor edited / donor original). Only for quantities on a ratio scale with a non-zero donor original. |

  Example: donor 100 → 110 Nm onto a recipient original of 80 Nm gives 110 (absolute), 90
  (difference) or 88 Nm (percent). If the recipient already holds 84 Nm, show it beside the
  proposal.
- **CMP-7 [R1]** Before applying, preview definition changes, shared-axis effects,
  quantisation, exact destination byte ranges and skipped items. Known checksum storage is
  excluded. Acceptance is bound to the recipient's current revision, applies atomically and
  records donor, version and mode.

---

## 9. File support

| Format | Milestone | Rule |
|---|---|---|
| Raw BIN in/out | A | Import as a new project or as a version. Export the selected element. An unchanged image round-trips byte for byte. |
| Intel HEX, Motorola S-record in/out | A | Preserve occupied ranges and start-address records. Validate record checksums, lengths and overlaps; reject conflicts with line/address diagnostics. Sparse export needs an explicit range and fill choice. |
| LlandowEditor definition (native) | A | Local import/export; new pack or merge with preview. Round-trips every field. CSV **export** of a pack is local; publish the columns. |
| WinOLS CSV map list | A | **Read locally** (D11 as amended 10 Dec 2026): dropped on the window or chosen from the Maps tab; imported as a new pack or used to update an existing one through the merge preview. Report maps left out, settings not carried over, and maps whose listed values differ from the open file. |
| A2L, XDF, generic CSV | R1 | Via the conversion service (ONL-20). Publish an example-driven support matrix. |
| KP map packs | Development | Import through the signed conversion service and review the resulting pack. Qualify each revision with permitted fixtures and report imported and skipped maps. Handover |
| OLS projects | L | Qualify project conversion separately with permitted fixtures and report recovered and skipped objects. |
| DAMOS, vendor containers, scripts | L | By demand, via the conversion service. Opening a script never applies edits. |
| `.ltpack`, definition pack | R1 | FMT-2. |
| Ghidra / IDA / A2L symbol exchange | L | File export of regions, processor and labels; label import. |

Migration fixtures (R1):

1. **Recover an existing tune.** Import a single-element original BIN, its modified BIN as a
   version and a WinOLS CSV. Export the modified version with checksum correction off; its
   SHA-256 must equal the imported modified BIN.
2. **Resolve an all-elements address.** A 4,096-byte flash image first and a 256-byte EEPROM
   second, both addressed from zero. CSV address `4112` must locate EEPROM offset `0x10`.
   Editing that one-byte scalar changes only that EEPROM byte on export.

---

## 10. Checksums and export

- **CHK-1 [R1]** Each supported method declares its applicable ECU/software/layout variants,
  covered blocks, checksum storage and whether it needs an unmodified original.
- **CHK-2 [R1]** Because the original is user-set (D7), the app cannot know it is stock. It
  records how the original was identified; a method that needs a stock original shows
  `needs_original` unless that evidence exists.
- **CHK-3 [R1]** Per-block status: verified, stale/invalid, missing prerequisite, unsupported,
  failed. Uncovered areas stay visible. File-format record checksums are a separate matter.
- **CHK-4 [R1]** Correction is applied to derived output, never to the stored version, then
  the emitted file is reopened and rechecked. A verification failure is reported as a failure.
- **CHK-5 [A]** A user may export a modified image with unknown or uncorrected checksums after
  an explicit confirmation; the outcome is recorded. (Replaces v0.1's blanket "flashable
  `.bin` with checksums corrected".)
- **CHK-6 [R1]** Export receipt: source version, definition snapshot, original hash, edit
  summary, checksum module version, checked/unchecked blocks, settings and the emitted file's
  SHA-256. Repeating an export with identical inputs reproduces the same bytes.
- **CHK-7 [R1]** First public release ships independently verified correction for at least one
  precisely named variant, with a published support matrix. Method lookup is a service call.

---

## 11. Workbench and UX

### 11.1 Shell

- **UX-1 [A]** Workspace with several projects open (tabs/MDI), dockable dense panels: map
  tree, hex view, map views, properties, status bar. Session restore.
- **UX-2 [A]** WinOLS-familiar structure, terminology and workflow; our own visual design and
  assets. No copied artwork, icons or pixel layouts.
- **UX-3 [A]** Every command reachable from the keyboard and from a command palette that shows
  its shortcut. Shortcuts rebindable. Letter shortcuts yield to text entry. No default depends
  on a key that is missing from common layouts without an alternative. Defaults: Appendix C.
- **UX-4 [A]** Themes (dark, light, high contrast) and user-set semantic colours with scheme
  export/import.
- **UX-5 [L]** Localisation framework; named sessions.

### 11.2 Project browser

- **UX-10 [A]** Sortable, columnar list of every project under the configured roots: licence
  plate, make/model/series, build year, engine code, engine type, output (PS/kW), torque, use,
  ECU and software IDs, modified date. Columns reorderable and hideable. Filter tabs and an
  instant search box.
- **UX-11 [A]** The browser reads only a rebuildable per-root index fed from each project's
  `summary.json`. Target: open and filter in under 1 s at 10,000 projects. Opening a project
  directly works while the index rebuilds. The index is a cache; deleting it loses nothing.
- **UX-12 [A]** Selecting a project shows its version tree, notes, output/torque, checksum
  summary and linked files.

### 11.3 Version window

- **UX-20 [A]** Version tree with the VER-9 operations, the list of maps that differ from the
  original, per-version notes, state, output/torque, timestamps, SHA-256 and optional 8-bit
  sum, and linked files.

### 11.4 Extensions: plugins and MCP (D13)

The full plugin design is Appendix B and the MCP tool surface is Appendix A. What D13 fixes is
the architecture they share.

- **EXT-1 [A]** The core exposes one **extension interface**: read image bytes, read maps and
  values, propose map definitions, propose byte or map edits, log. Every write is a
  **proposal** that goes through the same preview → apply → single undo history as a UI edit
  (HEX-8). The UI itself uses this interface for its own edits, so there is no second,
  privileged write path to keep in step.
- **EXT-2 [A]** **Plugin host:** user-authored WASM components on `wasmtime`, deny-by-default
  capabilities, no filesystem or network, memory and time limits, install from a local folder
  with the capability list shown for approval (Appendix B).
- **EXT-3 [A]** Extension points in the alpha: **project automation command** and **map
  detector** (returns proposed maps into a plugin-owned pack). The interface is versioned and
  published; a plugin built for an older interface version is refused with a clear message,
  never run against a mismatched host.
- **EXT-4 [R1]** Extension points added: **checksum routine** and **import/export format**.
  Our own checksum modules are built on the same checksum interface (CHK-1), so first-party
  and user modules are verified and applied the same way.
- **EXT-5 [L]** Custom views/panels, scripts and a plugin signing/curation scheme. Scripts,
  the command line and MCP are proposed to share one UI-free **command engine**
  (`le-command`): a command registry, selectors by map, axis value or role, draft changesets
  applied as one undo step, checks, embedded Rhai scripts and saved recipes, and a headless
  CLI. See the command-engine proposal (proposal, §16 item 14).
- **EXT-6 [L]** **MCP is a bundled first-party extension** built on EXT-1: off by default,
  loopback only, bearer token, read / write / online scopes (Appendix A). It is not a
  sandboxed user plugin, because it must open a local socket and hold a token, which the
  plugin sandbox deliberately forbids. It adds no capability the extension interface lacks.
  Proposed: its tools are a small task-level set over the command engine (`context`, `view`,
  `run`, `changeset`, `check`, `apply`, `recipe`, `help`) rather than one tool per data
  fetch; see the command-engine proposal §9.
- **EXT-7 [A]** Plugins and MCP stop when the editor is locked (AUTH-22) and never see
  credentials, the installation key or session keys.
- **EXT-8 [A]** A plugin cannot call the gateway. Online results (identification, scan,
  conversion) reach a plugin only as project data the user has already accepted.

### 11.5 Live-data overlay and LTN priority channels (D14)

LTN is Llandow's open protocol for streaming live measurements over a local network (engine
speed, boost, lambda and so on, from a datalogger, dyno or instrument). The editor is an LTN
**client only**: it subscribes to channels that other devices publish and draws them over a
map. It never reads an ECU itself (D8). The wire format is **LTN Protocol v1**, defined in
`PROTOCOL.md` and `fixtures/session.json` of the LTN project
(a separate project). That project
also ships a Rust library. This section does not restate the wire format.

A **priority channel** is a channel that should be shown first. Priority comes from two
places:

- **Published by the source.** From version 1.1 of the protocol, each channel in a source's
  catalogue may carry a `priority` from 1 to 1,024, where 1 is the most important. It is a
  display hint, there so that every receiving device knows which channels to show. A source
  may publish none.
- **Chosen in the editor.** The user, or a map definition, marks channels inside the editor.

The published priority is the starting point and the editor-side choice wins. The editor
never sets or changes a priority on the wire, and its own choices stay inside the editor.

- **LTN-1 [L]** The editor connects to one or more LTN sources, found by LAN discovery or
  entered by host and port, and lists each source's channels with name, group, unit and
  published priority. Both LTN stream transports are supported: **TCP and WebSocket**. Live
  data is off until the user connects a source.
- **LTN-2 [L]** **Priority list.** The list starts with the channels a source has given a
  priority, in the order the protocol defines: lowest number first, then catalogue order.
  The user can add any channel, remove one and reorder the list, and those changes win over
  the published priority. Priority channels are shown first wherever channels are listed,
  and they fill the live read-outs by default. A source that publishes no priorities adds
  nothing to the list until the user marks its channels.
- **LTN-3 [L]** **Axis inputs.** A map definition can name the channel that feeds each axis
  (for example engine speed for X and load for Y). These channels count as priority for that
  map. When the map is open and its axis channels are live, the **operating-point overlay**
  starts by default: the current cell is highlighted and a cursor moves on the 2D and 3D
  views against the real axis values. The user can switch it off or pick other channels.
- **LTN-4 [L]** If a map has no axis inputs, the editor offers the priority list first when
  the user picks overlay channels. It does not guess a channel from its name or unit without
  showing the choice.
- **LTN-5 [L]** A change the user makes to the priority list, or an axis input, is stored as
  the channel's **source ID and channel ID**, with the last seen name and unit kept for
  display. It is kept **per project**, in the project folder (§4), so it travels with the
  project; there is no installation-wide list. It survives a reconnect and a replacement
  catalogue. A marked channel that the
  source no longer offers stays in the list, shown as unavailable; it is not removed
  silently. If two sources offer the same channel ID, the user chooses one. A published
  priority is not stored: it is read from the source's current catalogue, and a replacement
  catalogue can change it.
- **LTN-6 [L]** The editor subscribes only to the channels it is showing: the priority list,
  the axis inputs of open maps, and anything else the user has put on screen.
- **LTN-7 [L]** Priority changes order and defaults only, whether it is published or chosen
  in the editor. It never changes a sample's value, time or quality. A sample that is stale,
  `unavailable` or `error` is shown as such, and the overlay cursor is hidden rather than
  left at an old position.
- **LTN-8 [L]** **Recorded data first.** The same priority list, axis inputs and overlay work
  on a recorded log scrubbed over the map. A log that does not record the published
  priorities uses the editor-side list alone. This is delivered before the live connection
  (§14, L3).
- **LTN-9 [L]** Live data is display only. It never writes to the image, a map or a version,
  and it is **not available to plugins**, with no read-only capability planned. The overlay
  stops and clears when the editor locks
  (AUTH-22). LTN has no authentication or encryption, so incoming messages are treated as
  untrusted input, the protocol's size limits are enforced, and nothing received from a
  source is sent to our webservice.
- **LTN-10 [L]** The editor's LTN client implements protocol 1.1 or later. A receiver built
  for 1.0 refuses any catalogue that carries a priority, so an older client could not
  connect to a source that sets one. A source that publishes no priorities, including a 1.0
  publisher, is accepted as before.

---

## 12. Security (D6)

- **SEC-1 [A]** Signed builds: code-signing on Windows, notarisation on macOS, signed
  artifacts and checksums on Linux.
- **SEC-2 [A]** Valuable logic stays on the server. The client ships the UI, the hex/map
  engine and the gateway client.
- **SEC-3 [A]** Credentials only in the OS credential store; per-session signing keys in
  memory only. No hardware fingerprinting: the installation is identified by its own key.
- **SEC-4 [A]** No commercial packer or obfuscation pass.
- **SEC-5 [L]** Any later integrity check is scoped to our own process (no scanning of other
  software, drivers or files), uses no timing heuristics, and its only response is to end the
  online session. It never locks, alters or deletes a project.
- **SEC-6 [A]** Malformed project, pack, HEX/S-record and exchange files fail in a bounded way
  (fuzzed, no panics).
- **SEC-7 [A]** An update channel: the app can tell the user a newer build exists and where to
  get it; `update_required` at launch (AUTH-11) retires an old build.

---

## 13. Technology

- **TEC-1** A UI-independent **Rust core** holds binary I/O, address resolution, map maths,
  the change/undo transaction log, diff and transfer, checksum interfaces, project storage and
  the gateway client.
- **TEC-2** UI: prototype the dense grid with **egui + wgpu**. Decide after measuring
  selection, text input, scrolling and linked plotting on all three platforms. Fallback:
  Tauri 2 + Svelte. Not Electron, not .NET.
- **TEC-3** Packaging and cross-platform CI start during the spike.
- **TEC-4** No local scanner port in the core client (D3), which removes that work from the client. Plugins can detect maps locally (EXT-3).
- **TEC-5** The change/undo transaction log is designed as the extension interface of EXT-1
  from the first commit: UI edits, plugins and later MCP are all clients of it (D13).
  `wasmtime` is a core dependency from the alpha.

---

## 14. Milestones

| Milestone | Deliverable and exit condition |
|---|---|
| **S. Server gate + stack spike** (parallel) | Server: desktop sign-in client, registration, launch authorisation and identification (server gates A and B). Client: the hex-grid spike passes the responsiveness bar on all three OSes and the UI stack is chosen. Nothing else can ship without the server gate. |
| **A. Alpha** | A new installation registers, passes the launch check on each OS and completes import → automatic identification → define → edit → compare → export. Includes all **[A]** items: project browser, hex editor, hand-defined maps and packs, versions and As Original, cross-project compare, BIN/HEX/S-record, native JSON definition packs, explicit unchecked export, and the plugin host with its first two extension points (EXT-1…3). |
| **R1. First public release** | All **[R1]** items, including server map scan, detection, naming and library maps, hosted generic CSV/XDF/A2L conversion, local WinOLS CSV import, multi-element projects, both migration fixtures, Import Changes, `.ltpack` handoff, export receipts, one qualified checksum variant and a redistributable worked project. |
| **L1. Native WinOLS migration** | KP, then OLS, subject to converter ownership and permitted fixtures. |
| **L2. Workshop productivity** | MAP-12 items, VER-10, local map-labelling rules, axis-description profiles, batch import/export, cross-project content search, maps from an address table, QuickFix-style state toggles. |
| **L3. Extensions and overlays** | Command line, declarative scripts, plugin views and signing (EXT-5), the bundled MCP extension (EXT-6, Appendix A), Ghidra/IDA exchange, recorded-data overlays before any live LTN display, with priority channels (§11.5, LTN-1…10), process-scoped integrity checks. |

**Carried over from the v0.1 draft, not yet placed (audit of 10 Dec 2026; owner to confirm or drop).**
Kept here so they are not lost now the v0.1 draft is retired. Until the owner decides, they count as L2/L3:

| From the v0.1 draft | Item | Proposed |
|---|---|---|
| §5.13 | AutoUpdate / AutoImport: automatic assembly of versions | L2 |
| §5.13 | Fleet operations: clone or propagate properties, find duplicate versions | L2 |
| §5.13 | Relocatable script model (groups, `search_by_mapid`, `set_map_property`) | L3, with declarative scripts |
| §3, §5.13 | Map-name templates, the =>Axis-Addr helper, leading digits, reverse axis | L2 |
| §5.13 | 3D measured-values overlay from an X/Y/value CSV | L3, with recorded-data overlays |
| §3, §5.13 | Virtual/data elements for similarity search | L2 |
| §5.3 | Pack export in a WinOLS-compatible format | L1, with KP |
| §5.7 | Export a map or selection as an image or CSV for reports | R1 |

---

## 15. Release acceptance

| Test | Pass condition |
|---|---|
| Registration | A fresh install shows the registration prompt. A valid emailed code registers it. Wrong, expired, superseded and already-used codes, and machine A's code on machine B, all leave the installation unregistered. |
| Launch check | (Mid-session behaviour is the next row.) With the network disconnected, the editor does not open and offers Retry; reconnecting and retrying opens it. A revoked installation, a disabled account and a retired build each stay closed with the right message. An expired refresh token leads to browser sign-in without a new email code. The check is answered by a standby server. No project file is changed by a failed check. |
| Mid-session lock | After a successful launch, make an unsaved edit and disconnect: for a one-minute drop the editor keeps working; after 5 minutes without a successful check it locks and no project content is visible, editable or exportable. Reconnect: it unlocks by itself with the edit, undo history and windows intact. Kill the app while locked and relaunch online: the edit is recovered. Revoke the installation mid-session: it locks at the next confirmation. Sleep and resume: content is not shown until a confirmation succeeds. An identification in flight when the connection dropped completes after unlock. With the gateway up but identification down, the editor stays unlocked and the import proceeds with identity pending. |
| Import and identification | A known file is identified from its hash without upload. An unknown file uploads, returns `unknown` and still imports. If the server keeps it, it holds exactly one copy keyed by its hash, linked to the account; importing a held file again on another machine uploads nothing. The upload contains no file name, vehicle or customer data. No web-editor project is created. |
| Workshop session | Find or hand-define a table, label its axes, switch packs, branch, set a different version As Original, and compare with a second project. Complete the map-defining loop by keyboard alone. |
| Original marker | After As Original, every version still rebuilds to its recorded hash and an earlier export reproduces byte for byte. |
| Discovery and reuse (R1) | The server scan finds a labelled table at its expected start, shape and byte order and rejects a named negative control. A rescan preserves accepted edits and dismissed candidates. A donor with one uniquely matched and one ambiguous map transfers only the resolved one. A stale preview makes zero writes. |
| Numerical integrity | Both byte orders, odd offsets, signed boundaries, a mixed-endian axis/table, a row-embedded axis, shared axes, a bit field, a zero denominator and an offset-unit percentage request. Undo restores original bytes and pack state. The diff contains only declared storage bits. |
| Format and migration | Both §9 fixtures; an unchanged native-pack round trip; a sparse HEX/S-record round trip with a gap and a start record, checked with an independent reader. A bad record or out-of-range map makes no partial change. |
| Handoff (R1) | On a second registered machine, inspect and import a `.ltpack` and reproduce the selected version's hash. A definitions-only pack contains no ROM bytes, unselected attachments or customer data. An incoming revision with an existing project ID opens a conflict review. |
| Recovery | Interrupt working edits, a multi-file save and a migration; reopen at the last complete commit with acknowledged work recovered. Purge the cache and verify every version hash. A second writer and a concurrent external edit cannot silently discard work. |
| Checksum qualification (R1) | For each advertised variant: independently verified original/edited vectors, a corrupt block, a near-match and a missing-original case. An unrelated image never receives a valid-family verdict. |
| Responsiveness | On one published reference machine per OS: 8 MiB BIN open to interactive < 300 ms; key to paint p95 < 16 ms; continuous scroll/pan at 60 fps; exact-pattern find-all < 150 ms; a warm 10,000-project index opens and filters < 1 s; launch check < 1 s on a normal connection. |
| Distribution | Install on clean Windows, macOS and Linux, register, run the worked project. Builds are signed/notarised. |

---

## 16. Still to confirm

**Choices made during the merge (not yet confirmed by the owner):**

1. *(Settled by the owner: check every minute, lock after 5 minutes — D9.)*
2. *(Settled by the owner: the server keeps uploaded binaries — D10.)* What follows from it
   is under "Decisions still needed", item 13.
3. *(Settled by the owner: the scan runs automatically after import — D12.)*
4. **Sequencing of agreed requirements.** Plugins are in from the alpha (D13). The MCP
   extension, Ghidra/IDA exchange and online OLS import are placed after the first public
   release (L1, L3) — confirmed by the owner. MCP as a *bundled first-party* extension rather than a sandboxed plugin
   (EXT-6) is confirmed by the owner.
5. **Import Changes and multi-element projects are in R1** — confirmed by the owner.

**Decisions still needed:**

6. **Server availability target** for the launch check, and whether a standby can answer it.
   Verify sign-in, token renewal and active sessions during a service outage.
7. **Scan size.** Test the full 64 MiB operation end to end and confirm that the
   scanner reports any uninspected ranges (ONL-15).
8. **Initial coverage.** Which ECU families for identification, map detection and the first
   checksum variant, and who maintains them.
9. **Switching cohort.** Permitted WinOLS exports from shops willing to test migration.
10. **UI stack**, after the spike; reference machines, supported OS versions, signing
    identities.
11. **Further WinOLS converters.** The development KP service covers revision 839. Select additional permitted revision fixtures and assign ownership for OLS.
12. **LTN stream.** *(Settled by the owner: the protocol source is LTN Protocol v1 in
    a separate project, and from protocol 1.1 a source publishes each channel's display
    priority in its catalogue so that receiving devices know which channels to show — D14,
    §11.5.)* *(Also settled by the owner: the user's changes to the priority list are kept
    per project — LTN-5; both TCP and WebSocket are supported — LTN-1; plugins stay cut off
    from live data — LTN-9.)* The other details in LTN-1…10 are proposals, and these points
    still need an answer before the overlay is scheduled:
    - **Editor-side choice:** D14 keeps the user's and a map definition's choice on top of
      the published priority, as in the first D14 wording. Confirm, or make the published
      priority the only one.
    - **Published against local:** how the user's changes combine with a published priority
      that later changes, for example when a replacement catalogue gives a priority to a
      channel the user removed from the list.
    - **Several sources:** how the published priorities of different sources merge into one
      list. The protocol ranks channels within one catalogue only.
    - **Axis inputs in definition packs:** whether a pack may carry axis-input channel IDs
      when it is shared in a `.ltpack`, given that channel IDs differ between loggers.
    - **Recorded log format:** which file the recorded overlay reads (an LTN capture,
      a dyno sheet or a CSV file), since LTN v1 defines a live stream and no log file, and whether
      that file keeps each channel's published priority.
13. **Retention of uploaded binaries (D10):** how long they are kept; which provider staff may
    access them; whether a user can ask for theirs to be deleted; whether kept files may feed
    the map library or be shown to other users (they include customers' tuned files, so this
    needs explicit terms); and where they are stored and backed up. The terms and privacy
    notice should be reviewed before the first public release.
14. **Command engine, scripts and MCP** (the command-engine proposal,
    proposed 12 Dec 2026). Confirm the design: one UI-free command engine behind the
    command window, scripts, a headless CLI and MCP, with a task-level MCP tool set in place of
    the Appendix A list. Then: whether the registry, drafts and command window (its steps
    C1–C3) move before L3; whether an MCP apply always needs the user's click; who owns the
    map-role vocabulary (a `MapDef` format change); and whether recipes travel in `.ltpack`.

---

*Appendices A–D are carried over from the v0.1 draft. Section numbers quoted inside them refer
to v0.1. Two amendments apply: in Appendix A, `find_candidate_maps` is an **online** tool, not
a local scan (D3); and per D13 the plugin host ships from the alpha while MCP is a bundled
first-party extension on the same interface (§11.4), which takes precedence over the
"running app hosts the endpoint" wording and the "v1" extension-point list below. The
Appendix A tool table is proposed to be replaced by the task-level tools in
the command-engine proposal §9 (§16 item 14).*

## Appendix A — MCP interface (local)

The app exposes its **own MCP server** over the currently open project(s), so a user can
work on local projects from any MCP client.

- Tools mirror the shape of the existing LTEditor MCP where it makes sense (familiar names),
  but operate on the **local project**, not the web editor.

**Transport (recommended, settled unless owner objects):** the running app hosts the MCP
endpoint, so tools act on the project the user actually has open.

- Streamable HTTP bound to **`127.0.0.1` only**, random port, **off by default** (user
  enables it in settings; a status-bar indicator shows when it is on).
- Every request carries a per-install **bearer token** shown in settings; without it any
  local process or web page could drive the editor. Validate `Origin`/`Host` to block
  browser-based (DNS-rebinding) callers.
- A tiny `lteditor-mcp` stdio shim is shipped for clients that only speak stdio; it just
  proxies to the running app and holds no logic.

**Tool surface (v1), by scope:**

| Scope | Tools |
|---|---|
| **read** (default) | `list_projects`, `get_project`, `list_versions`, `list_maps`, `get_map_properties`, `read_map`, `read_bytes`, `find_bytes`, `find_candidate_maps` (local scan), `compare_versions`, `get_map_diff`, `list_comments` |
| **write** (opt-in per project) | `preview_map_edit` → `apply_map_edit`, `preview_byte_edit` → `apply_byte_edit`, `define_map`, `add_comment`, `create_version`, `export_version` (to a path inside the project folder only) |
| **online** (opt-in; needs sign-in) | `identify`, `import_definition`, `fetch_library_maps` |

**Safety rails:**

- **Preview → apply with a token.** A preview returns the exact before/after and a
  single-use token bound to (project, base version hash, edit). Apply fails if the project
  moved on since the preview. Nothing is written by a preview.
- **Applies never mutate a version in place**: they land in the working state and go through
  the same undo stack as a UI edit, so the user can undo anything an agent did.
- **No tool can** delete a project/version, overwrite `original.bin`, write outside the
  project folder, change settings, enable scopes, install plugins, or sign in/out.
- **The MCP layer never sees credentials.** `online` tools ask the core to make the gateway
  call; tokens and the signing key (§8) stay inside the core and are never returned in a
  tool result or log.
- Online tools count against the same account limits and gateway blocking as UI actions.
- Project text returned to a client (map names, comments, imported definitions) is data;
  tool descriptions say so, since definitions can come from third-party files.

---

## Appendix B — Plugin system (user-authored)

Users can extend the app with their own plugins.

**Runtime (recommended): WASM components on `wasmtime`**, with a typed host interface (WIT).
Sandboxed by construction, fast, and language-agnostic (Rust, C, AssemblyScript, etc.).
Lua/JS would each need their own sandbox hardening and give a weaker boundary.

**Extension points (v1):** map detector, checksum routine, import/export format, and
project automation (a command the user runs). Custom views/panels are **[P3]** — they need
a UI API we should not freeze early; v1 plugins return data and the host draws it.

**Capability model — deny by default:**

- A plugin is a folder: `plugin.toml` (id, version, extension points, requested
  capabilities) + `.wasm`. The user sees and approves the capability list at install.
- A plugin gets **no ambient authority**: no filesystem, network, clock-as-entropy, env,
  process or threads. No WASI filesystem/sockets are linked in at all.
- It only sees what the host passes in and what these host calls return:

| Capability | Grants |
|---|---|
| `image.read` | read bytes of the active version (and the original) by range |
| `maps.read` | list/read map definitions and values |
| `maps.propose` | return proposed map definitions (land in a plugin-owned map set) |
| `edits.propose` | return a proposed byte/map edit — shown as a preview the **user** applies |
| `log` | write to the plugin console |

- Plugins **never write directly**: every change is a proposal through the same
  preview → apply → undo path as §10. Checksum plugins return corrected bytes as a proposal.
- **Limits:** memory cap (default 256 MiB), fuel/epoch deadline per call (default 5 s,
  cancellable), output size cap. A trap or timeout kills that call, not the app.

**Boundary with §8/§9 (hard rules):**

- **No network capability exists** in v1, so a plugin cannot call the gateway or anything
  else. The signing key and tokens live in core memory that is not addressable from a WASM
  instance (separate linear memory); no host call returns them.
- Plugins are **data to the integrity check, not part of it**: the §9 self-check covers our
  own executable only and is not relaxed or "excluded" for plugins. Loading a `.wasm` does
  not patch host code, so nothing needs exempting.
- A plugin cannot observe or toggle the anti-debug/integrity state, and cannot enable MCP
  scopes or install other plugins.
- Loaded plugin ids/hashes are reported with gateway session attestation (§8) so the server
  can see the client is extended; a plugin still gets no online access.

**Declarative scripts:** a simple text format for find/replace/define-map automation (the
WinOLS script idea, done cleanly; *proposed: embedded Rhai over the command engine, where a
plain list of commands is already a valid script — the command-engine proposal §7*) — run by the host through the same proposal path. **[P2]**
*Scope: scripts and plugins are user-authored automation; we ship no defeat-device scripts
or plugin packs (§1 non-goals).*

**Distribution:** local folders the user installs. Optional signing and a curated list later.

---

## Appendix C — Keyboard shortcuts (initial scheme)

Single-letter, modeless where possible, in the map-finding loop — this is what makes an
expert fast. Customisable. Initial defaults (to refine):

| Key | Action |
|---|---|
| `M` / `W` | more / fewer columns |
| `#` | cycle data width (8/16/32/float) |
| `B` | cycle byte order (HiLo/LoHi) |
| `T` / `Shift+T` | next / previous view mode (text/2D/3D) |
| `Ctrl+←/→` | shift origin by one cell |
| `F` / `Shift+F` | next / previous detected map |
| `E` / `N` | next / previous difference |
| `Ctrl+G` | go to address |
| `Ctrl+F` / `F3` | find / find next |
| `Enter` / `=` / `%` | in-place edit / absolute / relative change |
| `I` | interpolate |
| `F11` | restore original (selection) |
| `Ctrl+Z` / `Ctrl+Y` | undo / redo |
| `Ctrl+K` | map list |
| `O` | toggle original/comparison display |
| `P` | preview selection as map (3D) |
| `Ctrl+C` / `Ctrl+V` | copy / paste (spreadsheet-compatible) |
| `Ctrl+Shift+0–9` / `Ctrl+0–9` | set / jump to bookmark |
| `Ctrl+Enter` | follow pointer at cursor (`Alt+←` back) |
| `Ctrl+Shift+P` | command palette |

Rules: single-letter keys act only when a grid has focus and no cell is being edited (typing
in a cell or text field always types); no shortcut depends on a specific keyboard layout
without a rebindable alternative (`#` is not a plain key on every layout).

---

## Appendix D — Reference apps

- **From WinOLS (behaviour to match):** permanent diff-vs-original, modeless hotkeys for the
  map loop, potential-map scan → one-key promotion with snapping assistant, 2D/3D views,
  rich map properties and axis model, powerful list filter, sync blocks, checksum plugins.
- **From ZedSuite (validated choices):** a Rust core = fast + small + portable (ZedSuite
  uses Tauri 2; we go pure-native egui/wgpu — see §2);
  delta-based versioning; strict evidence-based identification; clean `DetectedMap` schema;
  native checksum; themes; local-first project folders. We **add** what it lacks: HEX/S19
  I/O, A2L/CSV/DAMOS import (via our online converter), deep undo, online identification &
  map help, MCP, plugins, our gateway/auth.
- **From LinOLS (what to beat):** it's a small GPL Python/Linux tool (hex grid, 2D plot,
  find, diff, byte-order swap). We cover its whole surface and far more, cross-platform, and
  do not touch its GPL code.

### D.1 Competitor landscape (from research, 2026-12-09)

| Tool | Maker | Platform | Model | Stack |
|---|---|---|---|---|
| **WinOLS** | EVC (DE) | Windows only | **Address/structure-based** (our model) | **Native C++/MFC** (BCGSoft), `ols.64Bit.exe` |
| **Map3D (Cloud)** | CMD (IT) | Windows | Address-based + online "Cloud" | Windows app (closest comparator) |
| **ZedSuite** | ZedPerf | Win/mac/Linux | Address/detection-based | Tauri 2 + Rust (GPL) |
| **LinOLS** | 2CR | Linux | Hex/plot only | Python/tkinter (GPL) |
| **ECM Titanium** | Alientech (IT) | Windows (USB dongle) | **Driver-based** (100k+ driver DB) | — |
| **Swiftec** | — | Windows | **Driver/definition-leaning** | — (Senselock dongle) |

- **Confirms the native call:** WinOLS is a native C++ app; its feel on large hex dumps and
  3D surfaces is native-rendered. This is the evidence behind the §2 egui/wgpu recommendation.
- **Confirms the lane:** ECM Titanium and Swiftec are the **driver-based** model we explicitly
  reject (§1). Map3D is the true address-based + cloud comparator.
- **WinOLS parity bar** a switching user expects us to meet: address-based editing + manual &
  **potential-map** search; fast 2D/3D + always-on hex with 8/16-bit, signed, Motorola/Intel;
  diff absolute/%; a **large, maintained per-ECU-family checksum library** (EDC16/17, MED17,
  Tricore, MDG1… — a standing maintenance commitment, §5.6/§11); **DAMOS/A2L/XDF import**;
  a real project model with **`.ols`/map-pack import for migration** (switching-cost lever);
  **LUA/script + plugin ecosystem** (§11); and read/write-tool interop (CMD slave files,
  bFlash, Autotuner…) as later connectors.

**Licensing note:** the open reference apps (LinOLS, ZedSuite) are **GPL-3.0**; WinOLS,
ECM Titanium and Swiftec are proprietary. We take ideas and feature scope, **not code**. Our
codebase is independent and under our own licence (§15 Q11).

---
