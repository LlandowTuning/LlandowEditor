# The definition file (`.ltdef`): editor notes

The format is specified in [spec/ltdef/LTDEF.md](../spec/ltdef/LTDEF.md) (JSON Schema in
`spec/ltdef/schema/`, examples in `spec/ltdef/examples/`, licence in `spec/LICENSE.md`). This
page holds only what is about LlandowEditor itself: how it fills, reads and offers the format.
When this page and the specification differ, the specification is right.

Code: `crates/le-core/src/ltdef.rs` (container, target, memory, reading and writing),
`expr.rs` (formulas), `valuetable.rs`, `symbols.rs`, `faults.rs`, `patches.rs`, `maps.rs`
(the map model, shared with the project's pack files). The examples are opened by the real
reader in `crates/le-core/tests/format_example.rs` and `spec_examples.rs`; a test in `ltdef.rs`
checks that the JSON Schema names exactly the keys the writer can emit.

`.ltdef` replaces the earlier `.ltpack.json` export, which is no longer read.

The editor writes every definition as format 1.2 and opens files of version 1.0 to 1.2. LlandowEditor 0.0.11
writes the lowest of them that fits, mostly 1.0; each is 1.2 with something left out. The oldest minor version
opened from a file is `ltdef::OLDEST_MINOR_READ`: raising it makes older files refused with a message that names
their version. A file from a newer editor with the same major version still opens, with a note.
The answer of a conversion service or a converter plugin is read whatever version 1.x it has, because that is
part of their protocol (`ltdef::read_converted`). The maps are stored in the current format.

A map with reversed stored rows needs the feature `rowsReversed` in `requires`. See the
[example definition](../spec/ltdef/examples/reversed-rows.ltdef) and [corresponding project pack](../spec/ltproj/examples/reversed-rows.pack.json).

## What the editor fills in

- **`target`** from the project's file (`name`, `length`, `sha256`), the project's own ECU
  entries (maker, model, hardware, software and software version, vehicle part number) and the
  saved identification (maker, family, model, hardware, software, vehicle part number,
  processor), the project's entry first; `byteOrder` from the project's CPU profile; and
  `ecu.processor` from the entry, the identification or the CPU profile's name. What the project
  does not know is left out. No `checks` are written: nothing in a project says which bytes
  identify the file, and the hash already does. For a definition without an exact hash,
  the editor checks the selected memory’s original bytes, including when
  the user chooses a secondary memory.
- **`memory`** from the project file's image-backed regions, only when file offsets and
  processor addresses differ, and `ram` from its RAM and calibration RAM regions; other regions
  with no bytes are left out. Where the project has none, the memory the pack came with is
  written. On import it is kept with the pack and written back out; the editor does not yet use
  it to show processor addresses.
- **`definition.source`** records the chosen filename, format, skipped entries and
  conversion losses. A native LTDef keeps the source report but cannot claim a
  converter identity. For converted inputs the editor records the actual provider.

## Export and import

- **Export**: from a pack's menu, "Export definition...". The whole pack, or chosen maps with
  their folders (in the code, `ltdef::export`; the menus offer the whole pack). Patches go only
  with the whole pack. Value tables go with the maps: all of the pack's with the whole pack,
  only the ones the chosen maps use with a chosen set. Symbols and fault tables: the whole pack
  exports all of them; a chosen set takes the symbols its maps name as `inputs` (and the value
  tables those name) and no fault tables. The maps and patches must all be on one file of the
  project, or the export is refused, naming the files. A pack with no maps is exported for the
  project's first file.
- **Import** a native definition locally from **Maps → Import map list…** or drop
  it on a writable project. No account or plugin is needed. The editor refuses a
  mismatched length, a conflicting SHA-256 or a failed placement check. Without
  a target hash, review the fit before confirming the import.
- **Imported maps** holds one read-only pack per source file and original memory.
  Reimporting the same path for that memory replaces the whole pack, including
  its metadata. Editable copies in **Project maps** keep their own IDs and edits.
- **Other formats** use a ready converter. The editor validates returned LTDef
  through the same reader. The preview includes supported maps, symbols, value
  tables, fault tables and patches, with a report of any skipped entries.

## When maps move between packs

- **Value tables.** Value table IDs belong to their pack. When maps are put into another pack
  (copy or move, merging or updating from an import, copying a map's definition to the other
  window) the tables they name go with them: a table the target pack has with the same ID and
  content is shared; one with the same ID and different content is added under a new ID and the
  maps are changed to name it; one it does not have is added. A map that names a table its own
  pack does not have ends up with none. Maps skipped in a merge bring no tables. Copying within
  one pack, duplicating a pack, resizing and renaming change nothing about tables.
- **Colours and tooltips** of value table entries are part of the table: they are saved, exported,
  compared and carried along with it.
- **Symbols and fault tables.** Copying or moving a map takes the symbols it names in `inputs`
  (and the tables those name) by the same rule. Fault tables never travel with a map. A
  duplicated pack has all its symbols and fault tables.
- **Updating a pack from a file, or merging two packs.** It brings the maps chosen in the compare
  step with the value tables and symbols those maps name; then, whatever the choices, the symbols
  no map of the file names whose ID the pack does not have, and the fault tables whose ID the pack
  does not have. A symbol or fault table the pack already has with the same ID is never replaced
  or changed. The import window says both in words.
- **Resizing a project's file.** Symbols and fault tables move with the bytes. A `file` symbol
  with any byte cut is removed and the `inputs` that named it are cleared; a fault table is moved
  whole or removed whole and listed by name in the resize report. `ram` symbols are never touched.

## Editor behaviour the format leaves to programs

- A fault table's "switch off" is an edit of the table's own cells, previewed cell by cell and
  applied through the project's undo history and journal like any byte edit. Nothing is written to a
  read-only project.
- Fault code search reads the text as an OBD code (in columns shown as OBD) or as a hexadecimal
  number (`0x` or `$` first) for an exact match, and as part of the shown text, ignoring case, in
  every `code` and `customerCode` column.
- A map with a formula shows 3 decimals when it gives no `precision`; a step in shown units is
  worked out through the formula (the stored number nearest `shown + step`, or one further if that
  is the same cell). Axes with a formula are edited one breakpoint at a time.
- Typing a straight-line formula (`x * 0.75 - 48`) or a reciprocal (`6000000 / (x + 1)`) with no
  way back into Properties stores it as `factor`, `offset`, `preOffset` and `reciprocal`, with no
  `formula` and no feature in `requires`.
- The editor writes the map keys alphabetically.

## Not in the file

Binary data, versions, edits, notes, bookmarks and view settings (the project); checksum block
definitions (`checksums.json`); signatures or any way to locate maps in a different binary;
colours and window layouts (user settings).
