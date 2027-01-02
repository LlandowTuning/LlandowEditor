# Llandow Editor

Llandow Editor is a free, open-source editor for ECU calibration files, made by [Llandow Tuning](https://tuning.wales) in Wales. You open an ECU file, define or import the maps in it, edit them, keep every step as a version, and compare and carry changes between files.

- **Website and downloads:** [llandoweditor.tuning.wales](https://llandoweditor.tuning.wales)
- **Llandow Tuning:** [tuning.wales](https://tuning.wales)

> **Alpha test.** The editor is still in development. Some features are incomplete or do not work yet. Work on copies and keep your original files.

## What it does

- **Projects and versions.** A project is a plain folder on your computer. It holds the original file, every version you save with a note about what changed, the maps, your notes and the checksum blocks. You can go back to any version or branch from an earlier one. Import a whole folder of files as projects, keep a backup of the projects folder on another disk, and send a project as one file.
- **Hex view.** 8, 16 and 32 bit and floating point cells in either byte order, with factor and offset, a linked 2D view, find and replace, notes, bookmarks and the differences against the original. A split view shows the same file in two layouts at once.
- **Maps.** Define a map from a selection, with axes, conversions, bit fields and value tables. Edit it as a table, in 2D or in 3D, and preview a change before you apply it. Maps that are stored in parts can be edited as one table, and copies of a map can be kept in step.
- **Compare and transfer.** Compare two files, find matching maps even when the addresses have moved, and carry a change across as a difference, a percentage or an absolute value. Changes can be saved as a file and applied to another file after a review.
- **Checksums and export checks.** Define sum and CRC blocks, verify or correct them, and review what changed before a file is exported. Every export is recorded in the project.
- **File formats.** Open binary, Intel HEX and Motorola S-record files, also from inside a ZIP. Share map definitions as LTDef and keep whole projects as LTProj; both formats are documented.
- **Several screens.** Open a different file on each monitor and link the views so they scroll through matching areas together.
- **Plugins.** WebAssembly plugins run in a sandbox, can only propose changes for you to review, and get no access until you grant it. A Rust SDK with examples is included.
- **AI agents.** A local MCP server lets an agent inspect the maps of an open project, and propose edits that you review before they are applied.

The editor works offline and needs no account, and its Help is built in. Online services from Llandow Tuning, such as ECU identification and definition conversion, are optional and can be switched off on the sign-in screen.

## Get it

| Platform | Status |
|---|---|
| Windows x64 | [Download the alpha](https://llandoweditor.tuning.wales/updates/). It installs for your own Windows user without administrator rights and updates itself at each start. |
| Windows x64, macOS on Apple silicon and Linux x64 | [Standalone alpha packages](https://llandoweditor.tuning.wales/#downloads) with manual updates. |

The source code of every release is on the same downloads page, with the licences.

## Find out more

| | |
|---|---|
| All features | [llandoweditor.tuning.wales/features](https://llandoweditor.tuning.wales/features/) |
| Compared with WinOLS and Swiftec | [llandoweditor.tuning.wales/comparison](https://llandoweditor.tuning.wales/comparison/) |
| Guides and example files | [llandoweditor.tuning.wales/guides](https://llandoweditor.tuning.wales/guides/) |
| Plugins and the SDK | [llandoweditor.tuning.wales/plugins](https://llandoweditor.tuning.wales/plugins/) |
| The LTDef and LTProj formats | [llandoweditor.tuning.wales/formats](https://llandoweditor.tuning.wales/formats/) |
| Commands and scripting | [llandoweditor.tuning.wales/commands](https://llandoweditor.tuning.wales/commands/) |
| Why we built it | [llandoweditor.tuning.wales/how-it-started](https://llandoweditor.tuning.wales/how-it-started/) |
| Tuning services, the web editor and accounts | [tuning.wales](https://tuning.wales) |

## Connecting an AI agent

Open a project and choose **Plugins → Agent (MCP) → Start read-only**.
**Copy MCP config** connects a local client to this project through the
`llandoweditor-mcp` bridge. Keep the temporary token private. The agent can
inspect map definitions, engineering values, candidates and changes. To try
an edit, enable **Allow reviewed edits** and review the exact draft in the
editor. Apply changes to the working image in one undo step.

See [the MCP guide](docs/MCP.md) for the tool arguments, examples and checks.

## Working in several hex windows

When you start the editor without a file or project, choose **Continue** on
the welcome screen to enter Workspace. Tick **Don’t show again** to skip it
on future launches. Open **Workspace → Help → Welcome screen** to see it
again or clear the tick. Reopening the last project skips this screen.

See [editor workflows](docs/EDITOR-WORKFLOWS.md) for transfers, merging, mirror ranges, named states and PDF reports. The guides to [editing and searching](docs/EDIT-AND-SEARCH.md), [library reviews](docs/LIBRARY-REVIEWS.md) and [Analyser](docs/ANALYSER.md) cover the remaining tools.

Start in **Workspace**. Choose a project, select a version and click
**Open in new hex window**. Repeat for another version or another car.
Choosing a version that is already open brings its window forward.
**Plugins** and **Settings** are available before you open a file. Use
**Recent projects** to reopen a project outside the current folder.
**Open container…** appears in Projects when the online service is available.

**Open projects** also lists projects opened from a command line or script.
For example, `llandoweditor "Car A.ltproj" "Car B.ltproj"` opens both in
the running Workspace for that user and editor build. Opening the same project
again brings its existing editor forward and keeps any MCP connection active.
The test and production builds have separate Workspaces. A standalone binary
appears under **Standalone files**. On close, you can save its edits to a new
`.bin` without replacing the source file.

Each editor keeps its own title and tab colour until you close it. Its map
windows use the same colour, with matching markers in **Open projects**
and **Open map dialogs**. The **Workspace** button returns to the project list. The
**File** tab keeps the current version’s import, export, save and checksum
commands beside the hex view. Use **Compare** to choose another file.

- **Open projects** shows the full version tree for each open project. Use
  **Open** for a closed version, **Show** for an open window or select two
  open versions and click **Compare selected** to compare their live edits.
- Tick **Global editor sync** in **Hex view** or **Open projects** to share
  movement, scrolling and selection highlights. Editing or copying still uses
  the active window’s own selection. Each window has a signed hexadecimal
  **Offset** in bytes. Type a value and press Enter to apply or Esc to cancel.
  Use the field’s arrows or the Up and Down keys to step one byte. At a shared address
  of `0x1000`, offsets of `0`, `+0x100` and `-0x80` show `0x1000`, `0x1100`
  and `0xF80`. Positions follow in either direction. New windows start at
  zero. **Connect** in Compare takes priority for its pair.
- Editors for the same project share map definitions. **Undo map** and
  **Redo map** in the status bar act on the shared definitions. Edits to
  values, byte undo and recovery drafts belong to the individual version.
- **Save version** creates a named child and moves only that editor to the
  new version. **Close editor** asks what to do with unsaved edits. You can
  save a new version, overwrite an eligible version, discard edits or cancel.
  The first import and the version marked Original are protected.
  **Export file** writes a separate file.
- **Close project** lists its open windows and any recovered drafts. It
  rechecks every editor before releasing the project. Unopened recovery
  drafts are kept.
- Closing Workspace while editors are open minimises it to the taskbar.
  Choose **Help → Exit LlandowEditor** to close them together.

**Compatibility.** The editor opens the projects and definitions that
version 0.0.11 saves, and saves them in its current format. Builds before
0.0.11 may refuse a project saved by this one. See
[the project format](docs/PROJECT-FORMAT.md).

## Editing two chip files

Choose **LOW/HIGH…** in **Workspace → Projects**.
Choose two raw dumps and check their lengths and byte order.
**Interleaved** alternates bytes from equal-sized chips, with either LOW
or HIGH at even offsets. **Contiguous** joins the files in the chosen
order and allows different sizes. These settings determine the byte layout
independently of the editor's word display.

**Combine files** lets you review both files before sending them to the importer.
Check the returned image before creating the project. The project keeps
the order and both chip sizes when you save versions or reopen it. In
**Export file**, choose a binary base name such as `edited.bin`. Review
the combined image and the two output names, `edited.LOW.bin` and
`edited.HIGH.bin`. Neither output may already exist. Splitting requires
the original combined length and creates a receipt for each file.
Clear **Split into LOW and HIGH files** to write just `edited.bin`.
Intel HEX and S-record also export the combined image.

## Finding and editing related maps

Double-click a map in the hex or 2D view to open its own desktop window.
You can move it to another monitor. Its title identifies the project and
version whose values you’re editing. **Open map dialogs** above **Project maps**
lists the current version’s windows first, then any open on other versions
of this project. Click a row to bring a map forward or its × to close it.
The × beside an open map in **Project maps** closes it for the current version.
Right-click **Open map dialogs** or a map and choose **Close all map windows**
to close them across all open versions of this project.

Closing a hex editor automatically closes only that editor’s map dialogs.
Cancelling the save prompt keeps them open.

Right-click a map in **Map list** to **Pin to favourites** or **Mark as
advanced**. Choose **Favourites** for pinned maps, **Simple** to hide
advanced maps, or **All** to see both. These choices live in user settings
for the ECU maker and family. If the family is unknown, the editor uses
the ECU model and finally the individual project. Across projects the editor
matches a symbol or a map name, unit and dimensions, skipping ambiguous matches.

In a map window, **Units** changes how the values, X axis and Y axis
are displayed and entered. Each has its own choice of compatible units,
including bar, kPa and PSI for pressure. The choice lasts for that window.
**Use definition units** resets it. Switching units leaves the definition
and stored bytes unchanged.

To edit several maps, use Ctrl-click to toggle maps, Shift-click for a
range, or right-click and choose **Select all visible maps**. Select
**Edit selected maps**, choose an operation and **Preview changes**.
Operations use each map's definition units. Select a row to inspect the
before and after values, then **Apply selected** for one undo step.

To compare banks, right-click the source map and choose **Compare code
banks**. Approve the matching service’s request to look for matching
names, symbols or identical, non-flat Original tables. Enter a hexadecimal bank spacing to search by
address instead. Check the proposed targets and individual cell changes
before choosing **Synchronise selected**. Nothing is selected by default.
Synchronisation requires compatible storage, conversions and breakpoints.
It changes the selected values in one undo step and leaves axes alone.

## Reviewing map edits

The **Changed** filter and the dot in **Map list** include stored X and Y
breakpoints. Editing a shared axis marks each map that uses it. The map
table highlights the changed breakpoints in its headers.

Select cells and choose **Interpolate** in the map toolbar or right-click menu.
**Horizontal** keeps the ends of each row and **Vertical** keeps the ends of
each column. Select at least three cells along the chosen direction.
**Both directions** fills a block of at least 3 × 3 cells from the four corners,
including the edges. Spacing follows the axis values where they rise or fall
consistently and uses equal steps otherwise. **I** still works across rows
when the selection is wide enough and down columns otherwise.

Use **Checkpoint → Set checkpoint** in a map's header to remember the current
values and stored axes. Restore in one undoable step, replace the checkpoint,
or clear it. If restoring a breakpoint affects other maps, the menu lists
their packs, names and axes before you restore. Each map has one checkpoint
in memory. It survives closing the map window and clears when the working
file is reloaded, the map is removed or its layout changes.
The project Original stays unchanged.

**Export file** shows the destination, size and format above the report.
**Pre-export checks** counts changed maps, changed bytes and unmapped
bytes against the project Original, even when the editor is comparing
against another file. The local checks flag
edits to read-only or unconfirmed maps, values at storage limits, non-finite
values, values outside map bounds, repeated or out-of-order breakpoints and
changes outside the enabled maps and axes. This last group can include
checksum bytes, padding or unrelated bits in a packed field.

A large change means at least 50% of a nonzero Original value or half the
integer storage range. One-bit flags are excluded from this rule and the
storage limit warning. The warnings are advisory. Expand a category to see
up to 20 examples. Select a file offset to cancel export and jump to it in
the hex view. The confirmation and export buttons stay visible as you scroll.
Expand **Online checksum check** to review the upload terms before requesting
a check. If the service proposes corrections, review the changed ranges and
the second report. **Fix and export** applies the corrections in one undoable
step. **Export as is** keeps the current bytes.

## Log analysis and live telemetry

[Llandow Analyser](docs/ANALYSER.md) is the companion Rust application.
Choose **Maps → Analyser** in Llandow Editor to link open maps, or open the
analyser on its own and choose **Try example data**. It can compare recorded
runs and receive live channels from LTNexus Datalog and other LTN publishers.

## Build and run

You need Rust (the version in `RUST_VERSION` of
[`.github/workflows/ci.yml`](.github/workflows/ci.yml)) and a C compiler. Then:

```sh
cargo build --locked --release -p le-app -p le-analyser -p le-mcp
cargo run --release -p le-app          # opens the editor
cargo run --release -p le-analyser -- --example
rustup target add wasm32-unknown-unknown  # needed for the plugin tests
cargo test --locked --workspace        # the tests
```

The program is `target/release/llandoweditor`. Details, other platforms and
packaging are in [docs/BUILDING.md](docs/BUILDING.md). CI is set up to build and
test on Windows, macOS and Linux.

## File formats

Projects (`.ltproj`) and map definitions (`.ltdef`) are specified, with JSON
Schemas and examples, in [spec/](spec/README.md). Anyone may read and write these
formats without a licence; see [spec/LICENSE.md](spec/LICENSE.md).

## Plugins and the SDK

Install a local `.ltplugin` file from **Workspace → Plugins → Install package…** or drop it onto the editor.
Review its capabilities before granting access. Build the offline development tool with
`cargo build --locked -p le-ext --bin le-plugin`.

**You can write and sell closed-source plugins.** The [plugin exception](PLUGIN-EXCEPTION.md)
covers WebAssembly plugins that communicate with the editor only through its
documented plugin interface and contain no AGPL-covered editor code. See the
[plugin guide](docs/PLUGINS.md) and the [MIT-licensed Rust SDK and examples](crates/le-ext-sdk).

Providers can offer ECU identification, VIN lookup, file imports and map
recognition. Check [what each operation sends](docs/IMPORTS.md) and review
the provider’s terms before approving an upload.

## Licence

The editor is free software under the [GNU Affero General Public License, version 3 only](LICENSE).
If you distribute the editor, even modified or repackaged, you must make the
complete source for that version available to every recipient. If you incorporate
AGPL-covered editor code into another application and distribute it, **the whole
application must be open source under the AGPL**. If people use a modified
version over a network, you must prominently offer them its full source as a
free download.

See the [licensing guide](LICENSING.md) for examples, the
[name and attribution rules](NAME-AND-ATTRIBUTION.md) for unofficial builds
and the [third-party notices](THIRD-PARTY-NOTICES.md) for dependencies.

## Contributing and security

See [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request. To report a
vulnerability, see [SECURITY.md](SECURITY.md).

## Responsible use

LlandowEditor changes the calibration of an engine or transmission controller.
A wrong edit can damage an engine or a vehicle and make it unsafe. Changes may
also be illegal on public roads or affect emissions and type-approval compliance
in your country. Checksums are not corrected unless you set them up and use the
checksum tools. You are responsible for what you write to a vehicle; the
program comes with no warranty (see [LICENSING.md](LICENSING.md)).
