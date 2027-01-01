# Project folder format: editor notes

The format is specified in [spec/ltproj/LTPROJ.md](../spec/ltproj/LTPROJ.md) (JSON Schemas in
`spec/ltproj/schema/`, examples in `spec/ltproj/examples/`, licence in `spec/LICENSE.md`); the
definition file a pack is exported to is specified in [spec/ltdef/LTDEF.md](../spec/ltdef/LTDEF.md).
This page holds only what is about LlandowEditor itself. When this page and the specification
differ, the specification is right.

Code: `crates/le-core/src/project/` (`model.rs` has the manifest, `schema.rs` the format-number rule,
`versions.rs` the `.ltv` files, `journal.rs`, `backup.rs`, `resize.rs`), `crates/le-core/src/maps.rs`
(packs). `crates/le-core/tests/format_example.rs` opens `spec/ltproj/examples/Example.ltproj` and
`spec/ltdef/examples/example-maps.ltdef` with the real readers and checks the values the example holds;
`spec_examples.rs` opens the project made by the stand-alone script in `spec/tools/`;
`format_versions.rs` holds the format-number tests and the ignored fixture regenerator.

A pack file (`packs/<packId>.json`) is always written as schema 4 (`PACK_SCHEMA_VERSION`), whatever its maps use.
Schemas 1 to 3 are read too. A project with a pack of any other schema, or of one too low for what its maps use
(`Pack::check_schema`), does not open, even when that pack is switched off, so no map is ever edited with the
wrong layout.

`versions/versions.json` is always written as schema 2 (`VERSIONS_SCHEMA_VERSION`), with one working copy or
several, so opening another version of a project to edit needs no change of its format. Schema 1 is read too.

## Projects of an older editor

The editor converts nothing. It reads an older schema only where that is the current shape with something left
out, and writes the current number the next time it saves the file. LlandowEditor 0.0.11 gives each file the
lowest number that fits, so these are the numbers of its projects:

| File | Written | Read | Oldest read, set by |
|---|---|---|---|
| `versions/versions.json` | 2 | 1, 2 | `OLDEST_VERSIONS_READ` in `project/model.rs` |
| `packs/<packId>.json` | 4 | 1 to 4 | `OLDEST_PACK_READ` in `maps.rs` |
| `attachments/attachments.json` | 2 | 1, 2 | `OLDEST_ATTACHMENTS_READ` in `project/attachments.rs` |
| `bank-groups.json` | 2 | 1, 2 | Format 2 adds `keepInStep` on a group. It is written when a group is next changed. |
| Every other file | 1 | 1 | |

A number too low for what the file holds is refused: a version index of schema 1 with `workingDrafts`, a list of
schema 1 with a recording, a pack of schema 1 with reversed rows. So is a number below the oldest read, with a
message that an older LlandowEditor saved the file. An older or invalid `project.json`, version index, pack list
or pack stops the project from opening. An older or invalid attachment list, and a `receipts.json` with a receipt
that names no `job`, does not: the project opens without that list, says so, and never writes over it.

Refusing a project changes none of its files to another format. Opening one for writing can still create the
`.lteditor` cache folder with the writer lock, and first finishes a resize or an overwritten version that was
interrupted, before the version index and the packs are read.

## Raising the project format number

1. Change `SCHEMA_VERSION` in `model.rs`.
2. Regenerate the fixtures in `crates/le-core/tests/fixtures` and `spec/ltproj/examples/Example.ltproj`:
   `cargo test -p le-core --test format_versions -- --ignored regenerate_fixtures`.
3. Update the specification (`spec/ltproj/LTPROJ.md`, its schemas and change log) and regenerate
   `spec/ltproj/examples/minimal-by-script.ltproj` with `spec/tools/make_minimal_project.py` (command in
   `spec/README.md`). `python spec/tools/validate.py` must pass.

There is no conversion of an older project: after a bump, a project saved by an earlier editor is refused with
a message, unless the old number is given to `schema::check_at` as still readable. That is right only when the
old shape is the new one with something left out.

## Where projects live

All projects are in one projects folder (in Settings). The editor makes the folders itself and never asks
where to save:

- **New project from a .bin**: the folder is named from make, model, engine code and software number, as
  many as are filled in, else the .bin's name. Characters Windows does not allow become `_`. If the name
  is taken, ` (2)`, ` (3)` and so on are added. Nothing is overwritten.
- **Import a project**: copies a `.ltproj` from anywhere into the projects folder under a unique name,
  leaving out `.lteditor/` and temp files, and checks that the copy opens. If the check fails the copy is
  removed. A project already in the folder opens in place. For an external project, close the editing
  window first. Import takes a shared read lock and refuses an active writer. A source without a cache
  can still be imported from read-only media. If a writer creates its lock during that copy, the editor
  discards the copy. Import leaves the source unchanged.

## The project index

Not part of a project. One JSON file per projects folder, kept on this machine
(`%LOCALAPPDATA%\LlandowEditor\index\<hash of the folder path>.json` on Windows). It lists every
`.ltproj` folder found up to six levels under the projects folder (not inside projects, not in folders
whose name starts with `.`), each with the size and modification time of its `summary.json` and a copy of
it. A refresh re-reads only summaries whose size or time changed. Its format number is `INDEX_SCHEMA` in
`index.rs` (1); any other number, newer or older, is ignored and the index is rebuilt: it is a cache.

Two more caches lie beside the index, under the same name with another ending. Neither is part of a project,
and deleting one loses nothing: the editor builds it again.

| File | Constant | Holds |
|---|---|---|
| `<hash>.fingerprints.json` | `FINGERPRINT_SCHEMA` in `le-core/src/index/fingerprints.rs` (1) | A fingerprint of every saved image of every project, made in the background after the project list refreshes. **Search versions** uses it to find duplicate and similar images without opening every project. |
| `<hash>.definitions.json` | `MEMORY_VERSION` in `le-app/src/project/definitions.rs` (1) | What the editor read from the files of the definitions folder (the file each definition was made for, its software number and length), so the folder is not read whole at every open. It names the folder it is about: another folder, another version or a damaged file is the same as nothing known. |

## Identification

The editor can start identification when you choose a binary for a new project. If you create the
project before the service replies, the desktop keeps the request across editor and window changes.
For an existing project the lookup uses the first imported image even if you move the Original marker.
A match fills only empty ECU fields. The editor also records unknown and ambiguous answers.
An imported version has its own result in `version-identity.json`.

When the online extension is enabled, all windows share one queue. `pending-work.json` records the
target and image fingerprint. It contains neither image bytes nor service replies. The editor checks
the project, element, version and fingerprint before saving. It retries failed local saves from memory
and clears each target only after saving or deciding that the target is obsolete. A restart can repeat
an unfinished lookup. If you have multiple copies of a project, each folder has its own requests.

Without that service, or while it cannot answer, the ready identifiers of plugins and extensions are asked
(on another thread) when a project without `identity.json` is opened, and whenever the user chooses
"File: Identify the ECU with a plugin or extension" in the command palette. The answer with the highest
confidence is kept (a tie goes to the identifier registered first), as a matched answer, with the provider,
its confidence and its notes under `result.local`, and `source` in `identity.json` saying
`local identification by` and the provider. Nothing is queued for it, so nothing is "pending": with no
identifier at all the editor says nothing about identification, and with one that needs signing in or
configuring it says so.

## Saved DTC tables

A completed diagnostic trouble code (DTC) result from **Find maps** is saved in
[`diagnostics.json`](../spec/ltproj/schema/diagnostics-1.schema.json) inside the project.
This includes a successful result with zero codes. The report is independent of map selection and undo.
A later successful scan of the same memory and bytes replaces that report. A failed or unsupported
response leaves the last successful report available. A write failure appears in the review.

Choose **Saved DTC table** in the Maps pane, on the **File** or **Current project** tab, or in the command palette.
This read-only view works offline without the identification extension, including in a read-only copy.
The editor checks the active element ID, byte count and SHA-256 of the working image. Identical bytes
in the same memory can reuse the result across versions. A byte edit hides the report until the image
matches again. The online tool that changes DTC states has its own workflow.

The optional file travels with project copies. It contains table locations and diagnostic rows,
including any reported state, source, offsets and masks. It does not store the binary, account,
temporary upload references or map offers. Projects created before this feature can save a report
on the next successful scan. Opening a project or viewing its saved table never submits an image.

## Interrupted pack changes

The writer publishes a move, a merge or a grouped undo as one operation.
It validates each changed pack and checks its fingerprint before moving the
old index aside. It publishes the new `packs/packs.json` only after the pack
files are in place. A single change to an existing pack still uses one
atomic file replacement.

If the index is missing, preserve every file under `packs/`, including hidden
temporary files. On the next writable open, the editor holds the project lock
while `pack_edit.rs` reverses an interrupted operation. Recovery checks the project ID,
the old index and each affected file before restoring it. Files modified
outside the editor can prevent automatic recovery. Read-only opens leave
an interrupted operation untouched. A successfully published project uses
the same index and pack schemas as before.

## Source files of imported versions

The first import uses `properties.importSource` in `project.json`. Later file imports save the selected path as
`importPath` in their own entry in `versions/versions.json`, even when the file is converted or fitted to the project.
These paths can contain local or network directory names and travel with a shared project. They are for display only.
Renaming a version or moving the Original marker leaves each path with its import. Saves and duplicates do not inherit paths.
Old versions without a recorded source still open normally.

A project made from a WinOLS project has `properties.importSha256`, the SHA-256 of that file in lower-case hex.
A folder import skips a file that a project already records. The property is optional. Without it the editor
compares the source file the project keeps.

## Project fields of the user's own

A field the user defines in Preferences (Project fields) is stored in `properties` of `project.json`, and so in
`summary.json`, under the key `own.` followed by the field's name as typed: `"own.Paid": "Yes"`,
`"own.Dyno date": "2026-03-09"`. No key of the editor starts with `own.`, so a field can never take the place
of one of them. The value is text that reads well on its own: a number with a decimal point, a date as
`YYYY-MM-DD`, `Yes` or `No`. This is not a format change: `properties` has always been free for other keys, and
an older editor keeps them. The list of fields is per user (`project-fields.json`, below). A project that
holds an `own.` key the computer has no field for still shows it, as text, in Project properties, the project
list's details, its columns and its CSV file.

Imported projects can have several top-level versions. Each extra top-level version has `displayRoot` set to `true`.
Its `parentId` in the version index still links to the storage base. In `summary.json` the displayed parent is null.
When the converter supplies the original timestamps, `createdAt` and `sourceChangedAt` keep the source creation
and change times in UTC. Local saves and duplicates get their own creation time and omit `sourceChangedAt`.

## Intel HEX and Motorola S-record

Each text import stores its record layout in the version's element entry as `fileLayout`.
The working copy uses the layout of its base version. Saves and duplicates keep that layout.
A binary import starts without one. Projects created before this field was recorded have no
layout to restore, so confirm the address and occupied ranges before exporting those images.

Text export starts at the saved data address and keeps the execution address fixed. A change
to the data address moves the data records. By default only occupied ranges are written.
If a gap contains changed bytes, choose **Include gaps and write every byte** to export them.
Binary export always includes all bytes. Resizing preserves addresses of retained bytes and
treats padding as occupied. Placement is refused if the address space overflows, no records
remain or a leading or trailing gap would have to be invented.

## Files converted by plugins and extensions

A file that is not a plain binary or Intel HEX or S-record file is offered to the ready file converters of
the service registry when a project is made from it or it is imported as a version. A project holds one
binary per version, so when a converter gives several the user chooses one. The file itself is kept in
`attachments/` (kind `convertedFile`, linked to the version) with who converted it, which version and
contract of the converter, the plugin's hash for a plugin, the binary used and the converter's notes
(`conversion` in `attachments.json`). A conversion that fails creates nothing. Map lists are converted the same
way into `.ltdef` text, which goes through the ordinary reader and preview; the pack records the converter in
`source.converter`. An export records, in `receipts.json`, the provider of every checksum block it used
(`checksumMethods`). All of these keys are optional and added without a new format number.

## Recordings linked to saved binaries

A `.ltproj` project is a folder. Adding a recording writes a native `.ltlog` under
`attachments/<attachmentId>/` inside that folder. The project needs no second folder
next to it. The original file is left alone. Two runs can have the same name because
each entry has its own directory.

`attachments/attachments.json` lists `projectLog` entries with their source name,
format, duration, channel count and optional UTC start. Each entry names the tested
saved version and memory. Separate SHA-256 values identify the recording and the
rebuilt saved binary. A working draft cannot replace the saved image. Overwriting
a version leaves the association intact and a changed binary requires review.
Reassigning a log updates its entry without rewriting the recording. Reassign or
remove linked logs before deleting their version.

The attachment list is always written as schema 2 (`ATTACHMENTS_SCHEMA_VERSION`), with recordings or without. A
list of schema 1 is read, and is saved as schema 2 the next time it changes. One that names a recording is
refused whole: the project opens, says so, and does not write over it.

## Links to remote dyno runs

An optional run index at the project root holds links to remote recordings.
Creating a link records the project ID, historical run GUID, recording fingerprint,
start time in UTC milliseconds and display name. Each entry pins one saved version,
one memory and the SHA-256 of its rebuilt binary. The same run can be reassigned
explicitly. A display name can change without changing the recording's identity.

Only the references move with the project. The samples stay with the provider.
Opening a linked run requires access to that provider’s history.

Opening a linked run checks the remote identity and saved binary. Changed binary
bytes require review. Reassign or unlink a run before deleting its saved version.
Unlinking removes only the project's reference and works with the station offline.
The project writer checks the index for concurrent changes and replaces it atomically.

## Journal writing

One project lock covers all windows. The version tree, Original marker and map packs are shared. Each draft
has independent working bytes and a journal. With one draft the journal is `working/journal`.
With more, `workingDrafts` maps each saved base to its own file in `working/`. Saving creates a child
and moves only the saving draft to that child. Each journal keeps its name across saves. Opening the project
replays the default draft, and opening another version replays any pending edits on that version.
Switching between loaded drafts exchanges the active buffers in memory without writing the version index.

**Save over version** is an explicit close-time choice. It keeps the version ID, metadata and links.
The first import and the version marked Original cannot be overwritten. Directly dependent deltas
are materialised as full checkpoints before the parent changes. This can increase project size.
The changed image, active journal and version identification change together. The writer withdraws
the old index while publishing those changes and publishes the updated index last. On interrupted
publication the next writer checks the transaction hashes and restores the previous files or
finishes the committed change. Other versions and their edits retain their original bytes.

A background thread writes each journal so typing never waits for the disk. Edits
that arrive during a flush go out together in the next one. A line is acknowledged when it has been
flushed; the UI shows "saving..." until the latest edit is acknowledged. Undo and redo write the earlier
bytes back as further journal entries; the undo history itself is not kept on disk.

### Interrupted multi-range edits

A multi-range edit still uses one ordinary v1 line per changed range. For a flush containing such an
edit the writer first publishes a `.pending` companion to that journal atomically, for example
`working/journal.pending`. It contains the intended lines in
order, the four bytes `LTJ1`, the original journal length as a little-endian u64 and the SHA-256 of the
completed journal followed by those 12 trailer bytes. The marker is removed after syncing the journal,
before the writer acknowledges the flush. The writer maintains the journal hash incrementally. Ordinary
single-range edits, including independent keystrokes flushed together, do not create this file. A grouped
flush requires temporary space for its encoded lines plus 44 bytes, one extra file flush and a read-back
to verify the marker. The completed journal remains subject to the 256 MiB limit.

After an interruption, keep both files together. This editor verifies the marker, journal prefix, any
partially appended bytes and every v1 record against the working base before writing. A read-only open
shows the entire recovered edit in memory. The next writer appends just the missing bytes, syncs, and
removes the marker. If all lines had already reached disk, none are duplicated. A conflict stops the
open and leaves both files for inspection. Edits queued after a failed flush remain unacknowledged.

A v1 reader that does not understand `journal.pending` can see only part of the last edit if it opens an
interrupted project first. Reopen the project in this editor to finish recovery before using older tools.

## Files outside projects

Each has its own number, named in the code next to the file's reader:

| File | Constant | Rule |
|---|---|---|
| Selection file `.ltsel` | `SELECTION_VERSION` in `selection.rs` (1) | Specified in `spec/ltproj/LTPROJ.md` section 18. Read only when the number is exactly the current one. |
| Definition file `.ltdef` | `FORMAT_MAJOR` and `FORMAT_MINOR` in `ltdef.rs` | Specified in `spec/ltdef/LTDEF.md`. |
| A project as one file `.ltpack` | `FORMAT_VERSION` in `project/ltpack.rs` (1) | Specified in `spec/ltpack/LTPACK.md`; editor notes in [LTPACK-FORMAT.md](LTPACK-FORMAT.md). A newer number is refused, and so is a manifest key the editor does not know. |
| Waiting online work (`pending-work.json`, per user) | `SCHEMA_VERSION` in `le-services/src/queue.rs` (1) | Read only when exactly current; anything else is moved aside whole to `pending-work.json.damaged` and the queue starts empty. |

### Per-user files

The files in the user's configuration folder (`%APPDATA%\LlandowEditor` on Windows) are not part of any
project, and losing one costs a nuisance (a window layout, a grant to give again), not data. Each has its
own number (`crates/le-core/src/userfile.rs` has the shared rule):

| File | Constant | Holds |
|---|---|---|
| `settings.json` | `SETTINGS_VERSION` in `le-app/src/app/settings.rs` (1) | Projects folder, layout, theme, keys, recent projects |
| `plugins.json` | `PLUGINS_VERSION` in `le-app/src/services/plugins.rs` (1) | The plugins folder and an optional list of bundled plugin IDs already offered on this installation. Removing a bundled plugin keeps its ID in this list. |
| `plugin-grants.json` | `GRANTS_VERSION` in `le-ext/src/trust.rs` (1) | What the user granted each plugin |
| `extensions.json` | `EXTENSIONS_VERSION` in `le-app/src/services/extensions.rs` (1) | The extension block list, and the extensions the user accepted: an `accepted` list of `{id, version, usesHash}` (added without changing the number; a file without it accepts nothing) |
| `plugin-settings.json` | `SETTINGS_VERSION` in `le-ext/src/env.rs` (1) | The values of plugin settings, by plugin id. Secret settings and sign-in sessions are not in it: they are in the operating system credential store |
| `accepted-versions.json` (in the `extensions` folder) | `HIGHEST_VERSION` in `le-app/src/updates/companion.rs` (1) | By editor build (the SHA-256 of its executable) and extension id: the highest version accepted, and whether a later list withdrew it |
| `installation.json` | `INSTALLATION_VERSION` in `le-ext/src/identity.rs` (1) | This installation's serial number (`LE-XXXXX-XXXXX-XXXXX-XXXXX`), when it was made, and a note when it was made again because the file was damaged |
| `project-fields.json` | `FIELDS_VERSION` in `le-core/src/index/own.rs` (1) | The project fields the user defined: a `fields` list of `{name, kind}`, in the order the forms show them. `kind` is `text`, `number`, `date` or `yesNo`; one this build does not know reads as text |
| `checksum-profiles.json` | `PROFILES_VERSION` in `le-core/src/checksum/profiles.rs` (1) | The checksum profiles the user saved: named sets of checksum blocks, each with the ECU maker, ECU model and file size it was made for |
| `map-labels.json` | `LABELS_VERSION` in `le-core/src/maps/label_store.rs` (1) | The user's naming rules for potential maps, and the axis descriptions learned from confirmed maps |

- An **older** file, or one **with no `schemaVersion`** (or 0), is not read. It is treated as a file that cannot
  be read, below. Every release up to now wrote version 1, so their files are still read.
  `plugin-grants.json` is the exception: one without a number is read as version 1.
- A **newer** file is read as far as this build understands it. Before this build first overwrites it, the
  file is copied aside once, in the same folder, as `<name>.newer-<schemaVersion>.bak` (an existing copy is
  never replaced). If the copy cannot be made, the file is not overwritten.
- A file that **cannot be read** (cut short, not JSON, or with fields of the wrong kind) is never taken as
  permission for anything. Each file falls back to its safest state, as below, and before this build first
  overwrites it the file is copied aside once as `<name>.unreadable-<hash>.bak`, named by its contents. If the
  copy cannot be made, the file is not overwritten.
- `settings.json`: when it cannot be read, the defaults are used and the start screen says so once. Update
  checks are not a setting, and a key the editor does not know is ignored.
- `accepted-versions.json` (in the `extensions` folder): when it cannot be read, only the last accepted extension list limits what
  a new list may offer.
- `plugins.json`: when it cannot be read, no bundled plugin is installed again, because the file may have
  recorded that the user removed it.
- A missing, unreadable or newer `plugin-grants.json` grants nothing. Each plugin grant can include an optional
  `offerMaps` array of detector command IDs, empty by default. The grant hash covers both files. The host
  checks the full permission set and detector eligibility again before use.
- `extensions.json`: a missing file blocks nothing and accepts nothing. A corrupt or newer one accepts nothing, so
  an extension is then not started until the user accepts it again; the blocks that can still be read are
  honoured, and a signed account that would otherwise show its sign-in on first use counts as disabled until the
  user enables it in Plugins.
- `plugin-settings.json`: a missing, damaged or newer file means every setting is empty (a newer one is copied aside,
  as above). `installation.json`: a missing, damaged or newer file is replaced by a new serial number, which
  Help > About says.
- `project-fields.json`: a missing file defines no fields. A damaged or newer one is reported on the Project
  fields page of Preferences, defines no fields and is never written over, so nothing can be added or removed
  until the file is put right or moved away. Projects lose nothing either way: what they hold under `own.`
  is still shown, as text.
- The feedback outbox (`reports/*/*.json`) is the report exactly as it is sent to the server, so it has no
  version of its own: the report is the wire format. The files are written and read by the same build and
  removed once sent.

### Settings keys

`settings.json` holds one object. A key the editor does not know is ignored, and a value of the wrong kind
reads as its default. These keys were added after 0.0.12, all without changing `SETTINGS_VERSION`:

| Key | Holds | Default |
|---|---|---|
| `backup` | The backup of the projects folder: `folder`, `when` (`off`, `onClose`, `daily` or `weekly`), `keepDays` (0 keeps replaced and deleted files for ever), `backupId` (the backup the folder held at the last run), and how the last runs went: `lastGood`, `lastProblem`, `lastCheck`. See [BACKUP.md](BACKUP.md). | No folder, `off`, 90 days |
| `proxy` | The proxy for the update check and the reports: `mode` (`system`, `none` or `manual`) and `address` (`http://host:port`, used with `manual`). An address the editor would refuse is dropped when the file is read, so no password stays in the file. | `system` |
| `definitionsFolder` | A folder of the user's own `.ltdef` files, looked through for definitions made for a project's file. | Not set: the feature is off |
| `offerSimilarMaps` | After a project is made, look in the projects folder for projects with the same or nearly the same file and offer their maps. | `true` |
| `exportName` | The template of the name **Export file** suggests, with the placeholders `{project}`, `{version}`, `{element}`, `{hash}`, `{id}` and `{n}`. A template the editor refuses leaves the standard name in use. | The standard name |
| `checksumAutoCheck` | Check built-in checksum blocks again by itself after an edit. | `true` |
| `diffStepsOriginalOnly` | The difference steps stop only where the file differs from the Original. | `false` |
| `dataInspectorOpen`, `historyOpen` | Whether the data inspector and the History window are shown. | `false` |
| `lastSeenVersion` | The newest version of the editor started on this computer, for the notice after an update. | Not set |

The colours of map cells (lowest to highest value, raised, lowered) are further entries of the existing `colours`
object. The sets for colour-blind users are not stored as a choice: choosing one writes its colours there.

**Export settings…** writes a file of its own kind: `"format": "llandoweditor-settings"`, `"version": 1`
(`FORMAT` and `VERSION` in `le-app/src/app/settings/transfer.rs`), the shortcuts under `shortcuts`, and every
other setting except those that belong to one computer. Those are named in `STAYS` in the same file: the
projects folder, `definitionsFolder`, `backup`, `proxy`, the last project and recent projects, `lastSeenVersion`,
the two reporting switches, window places, `lowPerformance`, and the filters and map tags in use. A value that
holds a full path is never written or taken, whatever its key. On the way in, a file over 1 MiB, a newer
`version`, or a value of the wrong kind or out of range refuses the whole file.

## Things the format leaves to the editor

- **Opening in the editor.** When a project from a newer build has optional files this build cannot read,
  the editor lists them ("these files were written by a newer LlandowEditor and are left as they are:
  view.json (schema 2; this build reads up to 1)") and refuses every write to one of them with the same
  wording. Update LlandowEditor to use them.
- **Flags on maps.** `map-flags.json` (`project/map_flags.rs`) is read when a project's maps are first listed and
  again after any window of the editor saves a flag. A flag is saved at once, outside the undo history, by
  reading the file again, changing it and writing it whole. A project open read-only shows its flags and
  changes none. When a map is dragged to another pack its flag is written for the new place and kept for the
  old one, where undo puts the map back. Favourites and "advanced" marks are not in the project: they are the
  user's, in `settings.json`.
- **Joined tables.** `map-joins.json` (`le-core/src/maps/join/file.rs`) holds the joins the user saved. Making,
  renaming or forgetting a join writes this file and nothing else: no map, pack or byte changes. A join whose
  map is missing is kept and marked as needing review.
- **Bank groups kept in step.** `keepInStep` in `bank-groups.json` only asks for the review described in the
  specification. Edits made outside a member's map window are not copied; the group then shows as differing.
- **Locked versions.** A version is locked when its `state` text is exactly `Finished (locked)`, compared without
  regard to case or to spaces at either end (`LOCKED_STATE` in `project/versions/lock.rs`). The editor then
  refuses to save over or delete it, and to resize the project. Unlocking clears the state. An editor up to
  0.0.12 shows the text and keeps it, and does not enforce it.
- **Versions built from parts.** `builtFromParts` on a version records the base, the parts and the choices of
  the last build. The editor refuses hand edits to such a version until it is detached, which removes the key.
  An editor that does not know the key keeps it and treats the version as any other.
- **Bookmarks with a label.** A labelled bookmark is an entry of `comments.json`: a one-byte note that carries
  `"bookmark": true`, with the label as its text (`BOOKMARK_KEY` in `le-core/src/notes.rs`). The file's shape is
  unchanged, so an editor that does not know bookmarks shows each as a note. The numbered bookmarks 0 to 9 are
  still in `bookmarks.json`.
- **Resizing.** `Project::resize_preview` and `Project::resize_element` (`resize.rs`) are like WinOLS
  "Change project size". `Project::restore_resize_backup` puts a resize back, only while every file the
  resize wrote still has its recorded `newSha256`; an interrupted restore is finished by the next writer
  open. By hand: close the project, copy everything under the backup's `files/` over the project folder,
  delete any file the record lists as `created`, then make `elements/<elementId>.bin` read-only again.
- **CSV export of a pack** refuses reversed stored rows because the columns cannot describe that layout. Use `.ltdef` to keep it. The CSV is for reading only: one header line and one line per map, `;`-separated, CRLF
  line ends, UTF-8 with a byte order mark, numbers with `.`, addresses as `0x` hex. The columns are listed
  in the `pack_io.rs` module header. A map with a formula lists the values as shown; its `Factor` and
  `Offset` columns hold the nearest straight line.
- **Languages.** Switching a pack to another language moves each map's text in the old language into
  `translations` and takes out the new one; a map with no text in the new language keeps its own and
  records its language as `textLanguage`; switching back finds every text where it was.
- **Linked files.** An attachment of `kind` `mapList` is a map list file (WinOLS CSV, KP, A2L, XDF or a
  pack file) whose maps were imported, kept as it was so it can be exported again; the same file (by
  `sha256`) is kept once per pack.
- Comments have their full shape (`comments.json` holds notes and markers); `exports/` is not created yet.
