# The `.ltdef` map definition format

Format version 1.2. Specification text licensed under CC BY 4.0 (see
[../LICENSE.md](../LICENSE.md)). The schema, the examples and the tools beside this
file are MIT licensed. Anyone may write or read files in this format without a
licence or a fee.

## Contents

1. [Introduction](#1-introduction)
2. [Conventions and terms](#2-conventions-and-terms)
3. [The file](#3-the-file)
4. [Versions and features](#4-versions-and-features)
5. [Top-level keys](#5-top-level-keys)
6. [`definition`](#6-definition)
7. [`target`](#7-target)
8. [`memory`](#8-memory)
9. [Maps](#9-maps)
10. [Formulas](#10-formulas)
11. [`valueTables`](#11-valuetables)
12. [`symbols`](#12-symbols)
13. [`faultTables`](#13-faulttables)
14. [`patches`](#14-patches)
15. [Reading a file](#15-reading-a-file)
16. [Writing a file](#16-writing-a-file)
17. [Limits](#17-limits)
18. [Conformance](#18-conformance)
19. [Security considerations](#19-security-considerations)
20. [Change log](#20-change-log)
21. [Test vectors](#21-test-vectors)

## 1. Introduction

A `.ltdef` file holds the map definitions for **one binary file**: where each
map is in the file, how its numbers are stored, and how they are shown to a
person (for a map of boost pressure, the unit, the factor, the axes). It may
also describe the processor addresses that go with the file, named variables
in RAM, tables of fault codes, number-to-text tables and named sets of byte
changes. It is what a tuner exports to keep a definition or give it to someone
else, in the way a WinOLS KP file is.

A `.ltdef` file is not a project. It holds no binary data, no versions and no
edits; those live in the project folder described in
[../ltproj/LTPROJ.md](../ltproj/LTPROJ.md). It does not locate maps in other
binaries: a definition describes the file it was made for. A reader can tell how
well a file matches (section 7.2) and what to do about it is the user's decision.

The format is JSON. It is meant to be small enough to implement in an
afternoon and strict enough that two programs agree on the numbers a file shows.

Files that are checked by a JSON Schema ([schema/ltdef-1.schema.json](schema/ltdef-1.schema.json))
are not necessarily readable: the schema cannot express every rule. The rules
that only a reader can check are marked **(reader check)** below, and the
manifest in [examples/invalid/](examples/invalid/README.md) says which rules a
schema catches. Where this text and a schema differ, this text is right.

## 2. Conventions and terms

The key words MUST, MUST NOT, REQUIRED, SHALL, SHALL NOT, SHOULD, SHOULD NOT,
RECOMMENDED, MAY and OPTIONAL are to be interpreted as in RFC 2119 and RFC 8174
when, and only when, they appear in capitals.

* A **writer** is a program that produces `.ltdef` files. A **reader** is a
  program that uses them. A **validator** checks a file against this
  specification without using it.
* **Text** is a JSON string. A **number** is a JSON number. A **whole number**
  is a JSON number written without a fraction and without an exponent
  (`4`, not `4.0` and not `4e0`); where this document says whole number, a reader
  MAY refuse a value that is written otherwise, and the reference implementation
  does. **Boolean** is `true` or `false`. **Safe identifier** is text of 1 to 64
  characters, each one of `A-Z a-z 0-9 - _` (hyphen, underscore; no dot, no
  space). Identifiers are compared exactly, with case.
* Ranges written `a..b` include both ends. `u8`, `u32`, `u64` mean whole numbers
  from 0 to 255, 4294967295 and 18446744073709551615. A writer whose JSON
  numbers are binary doubles SHOULD NOT write whole numbers above
  9007199254740991, and a reader that holds numbers as doubles MAY refuse them.
* A **file offset** (also **address**, where the context is a position in the
  binary) is the number of bytes from the start of the file, from 0. A
  **processor address** is what the processor puts on its bus; section 8 relates
  the two. Every `address` in this format is a file offset unless it is called
  `cpuAddress`.
* "Default" means what a reader MUST assume when a key is missing or `null`.
  A key with no default is REQUIRED. A value of `null` is read as if the key were
  missing for every key whose type is shown here as "or `null`"; for other keys
  `null` is a wrong type and the file is not readable.
* Byte order words: **HiLo** is the high byte first (big-endian), **LoHi** the
  low byte first (little-endian).

## 3. The file

* A `.ltdef` file is **UTF-8** text holding **one JSON object** (RFC 8259). A
  writer MUST NOT write a byte order mark. A reader MUST accept a leading byte
  order mark (U+FEFF) and ignore it.
* The file name extension is `.ltdef`. There is no registered media type; use
  `application/json` where one is needed.
* The order of keys in an object has no meaning. Two keys of the same name in one
  object are a JSON error the reader MAY handle as it likes; a writer MUST NOT
  write them.
* A reader MUST ignore keys it does not know, in every object, at every depth,
  except where a rule below says otherwise. (This is what allows minor versions to add
  keys.) A writer MUST NOT write keys this document does not define in a file
  that claims to be version 1.2, but MAY write them in files of a later minor
  version it defines.
* Text that a person wrote (names, descriptions, comments) is free text. A
  reader MUST NOT interpret it as anything but text, and MUST NOT run, open or
  fetch anything that it names.
* Key names are in camelCase and are case sensitive.
* White space between tokens, line endings and indentation are not significant.
  A writer SHOULD indent with two spaces and end the file with a line feed.

Minimal valid file ([examples/minimal.ltdef](examples/minimal.ltdef)):

```json
{
  "format": "ltdef",
  "formatVersion": { "major": 1, "minor": 2 },
  "definition": { "name": "Minimal" },
  "target": { "length": 1024 }
}
```

## 4. Versions and features

| Key | Type | Meaning |
|---|---|---|
| `format` | text, REQUIRED | The constant text `ltdef`. Anything else: not a definition file. |
| `formatVersion.major` | whole number, REQUIRED | Raised when an older reader would misread the file. This document describes major 1. A value below 1 is not a version. |
| `formatVersion.minor` | whole number, default 0 | Raised when keys are added that an older reader may ignore. This document describes minor 2. Minor 0 and 1 are the same format with less in it: 1 has no `colour` and `tooltip` (section 11), and 0 also has no `rowsReversed`. |
| `requires` | list of text, or `null`, default none | Names of features the reader MUST understand to use the file correctly. |
| `writtenBy` | object, optional | `{ "app": text, "version": text }`, both required inside the object: the program that wrote the file. Information only; a reader MUST NOT accept or refuse a file because of it. |

### 4.1 What a reader does with the version

A reader MUST apply these rules in this order and stop at the first that refuses:

1. The text MUST be UTF-8 and a JSON object; otherwise refuse.
2. `format` MUST be the text `ltdef`; otherwise refuse as "not a definition file".
3. `formatVersion` MUST be an object whose `major` is a whole number of 1 or
   more; otherwise refuse as "no format version". (A missing `minor`, or
   one that is not a whole number, counts as 0.)
4. A `major` larger than the reader implements: refuse, and tell the user which
   version the file is (with `writtenBy` if present) and which versions the reader reads.
   A `major` of 1 with a `minor` below 2 is accepted and read by the same rules.
5. `requires`: absent or `null` means no features. A list of text values is the
   features. Anything else (a text, a number, a list with a non-text item):
   refuse. A feature the reader does not implement: refuse, and name the
   feature. (A reader MUST NOT read the file "as far as it can": the file would be
   read wrongly.) Rule 4 is applied before this one, so a file of a newer major
   version is refused for its version, not for its features.
6. A `minor` larger than the reader implements is accepted. The reader reads what
   it understands, ignores the rest, and SHOULD tell the user the file is from a newer
   program.

### 4.2 Features of version 1.2

| Feature | The file uses it when |
|---|---|
| `formula` | any map or any axis of a map has a `formula` |
| `valueTables` | the file has any value table (section 11), whether any map names it or not |
| `symbols` | the file has any symbol (section 12), or any map has `inputs` |
| `faultTables` | the file has any fault table (section 13) |
| `rowsReversed` | any exported map has `rowsReversed` set to true (section 9.3) |
| `axisLayout` | any memory axis has a non-zero `stride` or true `backwards` (section 9.5) |
| `cumulativeAxes` | any memory axis uses cumulative encoding (section 9.5) |
| `sourceMetadata` | any map or axis carries `sourceMetadata` (section 9.5) |

A file with reversed stored rows MUST have a minor version of at least 1 and MUST list `rowsReversed` in
`requires`. A reader MUST refuse the whole file if either is missing, even if it would otherwise skip that map. The required feature makes a reader that does not know
the layout refuse it before it can read or edit the wrong cells.
An absent or false `rowsReversed` preserves the original layout and needs no feature.

A writer MUST list in `requires` every feature the file uses and SHOULD list
nothing else, and SHOULD write the names in the order shown above. A file of
plain maps, with no feature, has an empty or missing `requires` and can be read
by the simplest reader. A reader of version 1.2 SHOULD implement all five
features (the reference implementation does). Patches (section 14) are not a feature: they are part of every file and a
reader MUST either implement them or ignore the whole `patches` list, and
SHOULD tell the user it did.

## 5. Top-level keys

| Key | Type | Default | Meaning |
|---|---|---|---|
| `format`, `formatVersion`, `requires`, `writtenBy` | | | Section 4. |
| `exportedAt` | text | empty | When the file was written, as a UTC time (below). Information only. |
| `definition` | object | REQUIRED | What the file is (section 6). |
| `target` | object | REQUIRED | The binary the definition is for (section 7). |
| `memory` | object or `null` | none | Processor addresses and RAM (section 8). |
| `folders` | list of text | empty | Folder paths, `/` between levels, including folders that hold no map. |
| `maps` | list of objects | empty | The maps (section 9). |
| `valueTables` | list of objects | empty | Section 11. At most 1000. |
| `symbols` | list of objects | empty | Section 12. At most 10000. |
| `faultTables` | list of objects | empty | Section 13. At most 100. |
| `patches` | list of objects | empty | Section 14. |

A **UTC time** is written `YYYY-MM-DDTHH:MM:SSZ` by writers (RFC 3339, in UTC, to
the second, with `Z`). Readers MUST NOT refuse a file because of the form of any
time in it; times are information.

## 6. `definition`

An object. `name` is REQUIRED; every other key is optional.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `id` | safe identifier | made up by the reader | A stable identifier of this definition. A reader that stores definitions MAY use it as its own identifier for the definition. **(reader check)** When present but not a safe identifier, the file is refused. |
| `name` | text | REQUIRED | The definition's name. |
| `description` | text | empty | |
| `author` | text | empty | |
| `licence` | text | empty | How the author allows the definition to be used. Free text. |
| `revision` | text | empty | The author's own version of the definition, for example `"3"`. |
| `createdAt` | text | empty | When the definition was first made. |
| `modifiedAt` | text or `null` | none | When the author last changed it. |
| `language` | language code or `null` | none | The language the names and descriptions in the file are written in. |
| `source` | object or `null` | none | Where the definition came from when it was converted from another format. |

A **language code** is text of 2 to 12 characters: the first a lower-case letter
`a-z`, then lower-case letters, digits and hyphens, and not ending with a hyphen:
`de`, `en`, `pt-br`, `zh-hans`. A code that is not of this form is refused wherever
it appears (`definition.language`, a map's `textLanguage`, the keys of a map's
`translations`). **(reader check for the file as a whole; the schema checks the pattern.)**

`source` records a conversion. All of its keys are optional:

| Key | Type | Meaning |
|---|---|---|
| `format` | text | The format converted from, for example `WinOLS KP`. |
| `fileName`, `title`, `author`, `version`, `importedAt` | text | What the source file said about itself, and when the conversion was made. |
| `losses` | list of `{ "what": text, "count": whole number }` | Settings of the source that the conversion could not carry over, and how many maps had each. |
| `skipped` | list of `{ "name": text, "reason": text }` (`reason` default empty) | Maps the conversion left out. |

A reader that keeps definitions SHOULD keep `source` as it is, so that what a
conversion could not carry stays with the definition.

## 7. `target`

The binary the definition is for. Only `length` is REQUIRED. The more keys a
writer gives, the better a reader can tell that the definition is on the wrong
file.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | text | empty | A name for the file, for example `Flash`. |
| `length` | u64 | REQUIRED | The size of the binary in bytes. |
| `sha256` | text | empty | SHA-256 of the exact file the definition was made on, as 64 hexadecimal digits (either case; a writer SHOULD use lower case). Compared without regard to case. |
| `byteOrder` | text | empty | `big` or `little`: the processor's byte order, as a hint. Any other text is kept and ignored. |
| `ecu` | object | empty | `maker`, `family`, `model`, `processor`: all text, all default empty. Information. |
| `hardwareNumber`, `softwareNumber`, `softwareVersion` | text | empty | Information. |
| `partNumbers` | list of text | empty | Information. |
| `checks` | list of `{ "address": u64, "bytes": text }` | empty | Bytes that must be present. `bytes` is hexadecimal digits, two per byte, either case, **not empty**. **(reader check)** A reader refuses a file with a check whose `bytes` is not hexadecimal, has an odd number of digits, or is empty. |

A writer MUST NOT invent values: a key it does not know is left out. In
particular a writer MUST NOT write a `sha256` that is not the hash of the
exact file, and MUST NOT write a `length` other than that file's.

### 7.1 Which file the maps go on

A reader that has several candidate files (a project with several images) picks
the one whose SHA-256 equals `target.sha256`; if there is none, the one whose
length equals `target.length`; if there is none and there is exactly one file,
that one. Otherwise it refuses the definition and says which files it has. When
a candidate has the target's hash it is the same file whatever its length is.

### 7.2 How well the file matches

With the chosen file, the reader reports one of:

* **same file**: the hash matches;
* **fits**: the length equals `length` and every check's bytes are present at its address;
* **different file**: the length differs, or a check fails (or cannot be confirmed because the bytes of the
  file are not available, or lie past its end). The reader SHOULD tell the user what differs and let
  the user decide whether to go on.

The decision belongs to the user: a reader MUST NOT silently apply a definition on a file
it classed as different.

## 8. `memory`

`memory` says how file offsets relate to processor addresses, so that a program can show
processor addresses and so that RAM addresses mean something. It is information for the
person; no key of a map, axis, fault table or patch is a processor address.

```json
"memory": {
  "regions": [ { "name": "Flash", "fileOffset": 0, "cpuAddress": 2147483648, "length": 2097152 } ],
  "ram":     [ { "name": "RAM", "cpuAddress": 3489660928, "length": 262144 } ]
}
```

| Key | Type | Meaning |
|---|---|---|
| `regions` | list, default empty | Parts of the file that have processor addresses: `fileOffset` (u64), `cpuAddress` (u64) and `length` (u64) are REQUIRED; `name` (text, default empty). |
| `ram` | list, default empty | Processor address ranges that have no bytes in the file: `cpuAddress` (u64) and `length` (u64) REQUIRED; `name` default empty. |

**(reader check)** Spans MUST NOT overlap: no two `regions` overlap in file offsets
(`fileOffset .. fileOffset+length`), and no two ranges among the `regions` and the `ram`
ranges together overlap in processor addresses (`cpuAddress .. cpuAddress+length`).
A span that has length 0 overlaps nothing and is ignored. A span whose end does not fit in 64 bits is invalid.
A reader refuses a file where these rules are broken. A file offset outside every region has no
processor address. Regions are not required to lie inside the file.

## 9. Maps

A **map** is a number, a curve or a table of numbers at an address of the file. A map has
`columns` x `rows` cells (a number is 1 x 1; a curve has one row), laid out as the keys
below say, and shows each stored number as a shown value.

### 9.1 Keys of a map

REQUIRED keys are in bold. A key whose type is "or `null`" is read as missing when `null`.

| Key | Type | Default | Meaning |
|---|---|---|---|
| **`mapId`** | safe identifier | | The map's stable identifier. Unique among the maps of the file. **(reader check)** A reader refuses the file when two maps share one or one is not a safe identifier. |
| **`name`** | text | | The map's name. Not empty and not only spaces, or the map is left out. |
| `symbol` | text | empty | The short name a tuner knows the map by (what WinOLS shows as `Id`). |
| `description` | text | empty | |
| `translations` | object | empty | Language code to `{ "name": text, "description": text }` (`description` default empty). Never holds the language the name is written in. |
| `textLanguage` | language code or `null` | none | The language `name` and `description` are written in, when it differs from `definition.language`. |
| `folder` | text | empty | Folder path, `/` between levels, empty for the top. |
| **`address`** | u64 | | File offset of the first physical number, independent of display transforms and stored row order. |
| **`columns`** | u32 | | Number of columns as shown, at least 1. |
| **`rows`** | u32 | | Number of rows as shown, at least 1. `columns` x `rows` MUST be at most 65536. |
| **`storage`** | storage type | | How one number is stored (section 9.2). |
| `signed` | boolean | false | Whether the stored whole number is signed. Ignored for floats. |
| `columnMajor` | boolean | false | Cells are stored column after column rather than row after row. |
| `rowsReversed` | boolean | false | Reverse the stored row index for cells only (section 9.3). Omit when false. |
| `cellStride` | whole number 0..65535 | 0 | Spare bytes after every cell. (WinOLS `SkipBytes`.) |
| `rowStride` | whole number 0..65535 | 0 | Spare bytes after every stored line, after the last cell's own `cellStride`. (WinOLS `LineSkipBytes`.) |
| `bits` | bit field or `null` | none | The value is a bit field of the storage word (section 9.4). |
| **`factor`** | number | | Without a `formula`: finite and not 0. With a formula: the nearest line (section 10.4), which a reader that has formulas ignores. |
| `offset` | number | 0 | Finite. |
| `preOffset` | number | 0 | Added to the stored number before `factor`. Finite. |
| `reciprocal` | boolean | false | Shown = `factor / (n + preOffset) + offset` instead of `(n + preOffset) x factor + offset`. |
| `formula` | formula or `null` | none | Section 10. Feature `formula`. |
| `precision` | u8 or `null` | automatic | Digits after the point when showing a value. Without it a map with a `formula` or `reciprocal` shows 3 digits. |
| `unit` | text | empty | The unit of the shown values. |
| `bounds` | `{ "min": number or null, "max": number or null }` | no bounds | The lowest and highest shown value an editor will write. Finite; `min` not above `max`. |
| `valueTexts` | list of `{ "stored": whole number, "text": text }` | empty | Stored numbers shown as text. `stored` is a 64-bit signed whole number; `text` is not empty and not only spaces. The first entry whose `stored` equals the stored number names it. |
| `valueTable` | safe identifier or `null` | none | A value table of the file (section 11). Feature `valueTables`. |
| `inputs` | object | none | `{ "x": id, "y": id, "output": id }`, each optional: symbols that drive the axes and that the output stands for (section 12). Feature `symbols`. |
| `initialShow` | string | `current` | Preferred cell display on opening the map. Choose `current`, `original`, `difference` or `percent`. A percentage shows the change from the display baseline. This optional preference leaves storage, scaling and edit permissions unchanged. |
| `transpose` | boolean | false | Shown with rows and columns swapped (section 9.3). |
| `mirrorX`, `mirrorY` | boolean | false | Shown with the columns, or the rows, in reverse order. |
| `xAxis`, `yAxis` | axis | index axis | The breakpoints across the columns and down the rows (section 9.5). |
| `comment` | text | empty | The tuner's own comment. |
| `readOnly` | boolean | false | An editor refuses edits of the map. |
| `step` | number or `null` | one stored count | What one plus or minus press adds, in shown units. |
| `coarseSteps` | u32 or `null` | 10 | How many steps a coarse press takes. |

A map MUST NOT have both a non-empty `valueTexts` and a `valueTable`: the map is
left out (section 15.4). A reader MUST ignore an `elementId` and a `potential` key in a map: the file has
one target, and only confirmed maps are exported. A writer MUST NOT write them.
The tuner's **folders**: a map's `folder` need not be listed in `folders`; a reader SHOULD
treat every `folder` as existing.

### 9.2 Storage types

| `storage` | Width (bytes) | Byte order | Number |
|---|---|---|---|
| `u8` | 1 | | whole, 0..255 (signed: -128..127) |
| `u16HiLo` | 2 | high byte first | whole, 0..65535 (signed: -32768..32767) |
| `u16LoHi` | 2 | low byte first | the same |
| `u32HiLo` | 4 | high byte first | whole, 0..4294967295 (signed: -2147483648..2147483647) |
| `u32LoHi` | 4 | low byte first | the same |
| `f32HiLo` | 4 | high byte first | IEEE 754 binary32 |
| `f32LoHi` | 4 | low byte first | the same |

The **stored number** `n` of a cell is the value of its bytes under this table,
as a number: a whole number (signed when the map's `signed` is true) or, for `f32`, the
binary32 value widened to a double (`signed` has no meaning). For a map with
`bits`, `n` is the bit field's value (section 9.4).

### 9.3 Layout: where each cell is

Let `width` be the storage's width, `cellStep = width + cellStride`. The grid as stored has
`storedRows x storedCols`: `rows x columns`, or `columns x rows` when `transpose` is true.

The **shown cell** `(row, col)` (from 0) is first moved through the mirrors, then through the
transpose, then through the stored row reversal to a **stored cell** `(r, c)`.

```text
r' = mirrorY ? rows - 1 - row : row
c' = mirrorX ? columns - 1 - col : col
(r, c) = transpose ? (c', r') : (r', c')
r = rowsReversed ? storedRows - 1 - r : r
```

`rowsReversed` leaves the axis breakpoints, base address and extent unchanged. A single stored row maps to itself.
The [reversed rows example](examples/reversed-rows.ltdef) uses two columns, three rows and big-endian
16-bit words. In a 44-byte zero-filled image put `1000, 2000, 3000` at 0x10 and `50, 51, 30, 31, 10, 11` at 0x20.
The first displayed row has breakpoint 1000 and values 10 and 11 at offsets 0x28 and 0x2A. Editing its second
value to 12 changes the word at 0x2A to `00 0C`. With `mirrorY` also set, the first displayed row has
breakpoint 3000 and values 50 and 51. Neither setting changes the bytes until a cell is edited.

In the stored grid a **line** is a stored row (when `columnMajor` is false) or a stored column
(when it is true); `along` counts the cells inside a line:

```text
(line, along) = columnMajor ? (c, r) : (r, c)
cellsPerLine  = columnMajor ? storedRows : storedCols
lineStep      = cellsPerLine * cellStep + rowStride
offset(cell)  = address + line * lineStep + along * cellStep
```

The cell occupies `offset .. offset + width`. The map's extent runs from `address` to the end of the
last stored cell (the cell with the greatest line and along). The bytes in a stride
belong to nobody; they are not the map's.

Example: `address` 0x100, `u16LoHi`, `cellStride` 2, 3 columns, 2 rows. `cellStep` is 4. Row-major: `lineStep` is
3 x 4 = 12 and shown cell (1, 1) is at 0x100 + 12 + 4 = 0x110. Column-major: `lineStep` is 2 x 4 = 8 and the
same cell is at 0x100 + 8 + 4 = 0x10C.

### 9.4 Bit fields

`bits` is `{ "offset": u8, "width": u8 }`. The storage word is read as a whole number
under the storage type (never signed for this step); the stored number is

```text
field = (word >> offset) & (2^width - 1)
```

and, when `signed` is true, the field is sign-extended from `width` bits. **(reader check)** `width` is at least 1;
`offset + width` MUST NOT exceed the width of the storage in bits; the storage MUST be a whole-number type. A map
that breaks this is left out. Writing a value into a bit field changes only the field's bits and keeps the
others as they are.

### 9.5 Axes

A memory axis may contain `stride` (0–65535 spare bytes per breakpoint, default 0) and `backwards`
(boolean, default false). These keys are on the axis object itself. Reversing only the breakpoints leaves
the map's cell order unchanged. Spare bytes are excluded from reads, writes and overlap checks.
Use of either non-default value requires `axisLayout`.

The optional `encoding` property defaults to `direct`. Values `add` and `subtract` require the `cumulativeAxes` feature, integer memory storage and linear scaling. Read the first word as an absolute count. In increasing address order, add or subtract each following word from the running count. Apply the factor and offset to each absolute count, then apply display reversals.

Maps and axes may carry an optional `sourceMetadata` object, requiring the feature of the same name.
It preserves `source`, `channelId`, `symbol` and up to 32 `scales`. Each scale records its
`name`, `category`, `unit`, `format`, `expression` and `inverse`. Text defaults to empty, with a limit
of 1024 UTF-8 bytes per field, or 512 for expressions and inverses. All fields are for reference.
Readers must never execute the source expressions or automatically bind recorded channel IDs.

For an index axis, `sourceMetadata.labels` may contain one caption per column (X) or row (Y).
Omitting the list or leaving it empty uses the numeric headers. Each caption is at most
1024 UTF-8 bytes and may contain no control characters. An empty string leaves its header
blank and still counts as one point. Captions follow the axis order before display mirrors.
The numeric coordinates remain 0, 1, 2 and so on. Readers without caption support may
display these coordinates. Other axis sources and map-level metadata must omit the list
or leave it empty.

An axis is an object. `source` is REQUIRED; `name` and `unit` (text, default empty), and `precision` (u8 or `null`, default
automatic) are optional. `source` is an object with a `kind`:

| `kind` | Other keys | Breakpoint `i` is |
|---|---|---|
| `index` | none | the number `i` (0, 1, 2, ...) |
| `fixed` | `values`: list of finite numbers, **exactly `count` of them** | `values[i]` as shown |
| `memory` | `address` (u64), `storage`, `signed`, `factor`, `offset`: all REQUIRED; `formula` optional | read at `address + index x (width + stride)`. Reverse the index when exactly one of `backwards` and the corresponding display mirror is set. |
| `embeddedInRow` | `storage`, `signed`, `factor`, `offset`: all REQUIRED; `formula` optional | stored `width` bytes before the first cell of line `i`: for a Y axis the offset of shown cell `(i, 0)`, for an X axis the offset of shown cell `(0, i)`, minus `width` |

where `count` is `columns` for an X axis and `rows` for a Y axis. A breakpoint read from the file is
converted like a map's stored number: `shown = n x factor + offset`, or through `formula`
when the source has one (section 10). **(reader check)** The `fixed` list MUST have exactly `count` values, each finite: a `fixed` axis whose
list is shorter or longer than `count` makes the map not valid (section 9.8). (Version 1.0 of this document first said the length was not required to
equal the count and that a missing value read as not-a-number; that was never written by the reference implementation, and a file that relied on it is now refused by item,
see section 20.)

`embeddedInRow` is for the many ECUs that keep each row's breakpoint in the bytes just before the row's
first value. **(reader check)** For such an axis the map MUST be stored in the direction that has the
breakpoints in front of its lines: a Y axis needs `columnMajor` false and an X axis needs `columnMajor` true; `address` MUST be at least
the axis's width; and when the axis has more than one line, `cellStride + rowStride` MUST be at least the axis's
width, so that the breakpoints do not overlap the cells. A map with an `embeddedInRow` axis MUST NOT use `transpose`, `mirrorX`, `mirrorY` or `rowsReversed`. A map that
breaks these is left out.

### 9.6 From the stored number to the shown value

For a cell with stored number `n` (section 9.2):

1. If the map has a `formula`: `shown = toShown(n)` (section 10). A result that is not a finite number
   is an **error cell**: it is shown as an error and MUST NOT be written back.
2. Otherwise, with `m = n + preOffset`: if `reciprocal` then `shown = factor / m + offset` else `shown = m x factor + offset`.
   Arithmetic is IEEE 754 binary64. A non-finite result (`m` is 0) is an error cell.

`bounds`, `step` and `precision` apply to the shown value.

### 9.7 From a shown value to the stored number

To store a shown value `v` (an edit):

1. If the map has no `formula`: `n = reciprocal ? factor / (v - offset) : (v - offset) / factor`, then `n = n - preOffset`.
2. If the map has a `formula` with `toStored`: `n = toStored(v)`, which MUST be finite or the edit is refused.
3. If it has a `formula` without `toStored`: `n` is found by search (section 10.3), or the map is read-only.
4. `n` is rounded to the nearest whole number, **ties to the even number** (2.5 gives 2, 3.5 gives 4), for whole-number storage and for bit fields. NaN gives 0
   and counts as clamped.
5. The whole number is clamped to what the storage (or bit field, with its sign) can hold; the
   edit reports that it was clamped. For a float storage `n` is converted to binary32; a finite `n`
   that overflows binary32 becomes the largest finite binary32 of its sign, and counts as clamped.
6. With a `formula`, the stored number's shown value MUST be finite, or the edit is refused.

After a write the cell shows `shown(stored)`, which can differ from `v` (rounding, clamping); a program SHOULD always show the
value computed from the stored number, not the value typed.

### 9.8 Validity of a map

A map is **valid** when every rule of this section holds: it has its required keys; `name` is not blank;
`columns` and `rows` are at least 1 and their product is at most 65536; without a `formula`, `factor` is finite and not 0 and `offset` and `preOffset` are finite
(a non-finite number cannot be written in JSON, so this concerns readers that accept extensions); both formulas parse
(section 10); `valueTable` is a safe identifier; not both `valueTexts` and `valueTable`; `bounds` finite with `min` not above `max`;
every `valueTexts` text non-blank; the strides at most 65535; the bit field rules (9.4); the embedded axis rules (9.5); each `fixed` axis has exactly `count` finite values (9.5);
the sizes of its texts and lists are within section 17 (name, symbol, unit, `mapId`, texts of numbers and translated names at most 1,024 bytes; description, comment and
translated descriptions at most 65,536 bytes; `folder` at most 4,096 bytes; `valueTexts` at most 10,000 entries; `translations` at most 64 languages);
and **every byte the map or its axes read lies inside the file**: the cells (cell offsets and widths, without arithmetic
overflow), the breakpoints of `memory` and `embeddedInRow` axes. A reader MUST work out the farthest byte with checked arithmetic (a 64-bit `address`, `columns` x `rows`, the strides and the
width can together exceed the range of a 64-bit number, and a 32-bit reader's own range is smaller still) and refuse the map when it cannot, before it adds or multiplies in any other type. A map that is not valid is **left out** (section 15.4). In the map's own file
(`target.length` bytes long) nothing of it can lie past the end.

## 10. Formulas

A `formula` replaces `factor`, `offset`, `preOffset` and `reciprocal` for conversions
that are not a straight line or a reciprocal. It is an object:

```json
"formula": { "toShown": "x * x * 0.0001 - 40", "toStored": "sqrt((y + 40) / 0.0001)" }
```

`toShown` (REQUIRED) gives the shown value from the stored number, which is called `x`.
`toStored` (optional) gives the stored number from the shown value, which is called `y`. Each is text in the
expression language below, at most 512 bytes.

### 10.1 The expression language

```ebnf
expr     = term , { ( "+" | "-" ) , term } ;
term     = unary , { ( "*" | "/" ) , unary } ;
unary    = "-" , unary | power ;
power    = atom , [ "^" , unary ] ;
atom     = number | variable | function | "(" , expr , ")" ;
function = name , "(" , expr , [ "," , expr ] , ")" ;
number   = digits , [ "." , digits ] , [ exponent ]
         | "." , digits , [ exponent ]
         | digits , "." , [ exponent ] ;
exponent = ( "e" | "E" ) , [ "+" | "-" ] , digits ;
digits   = digit , { digit } ;
variable = "x" | "y" ;
name     = ( letter | "_" ) , { letter | digit | "_" } ;
```

Tokens may be separated by any number of spaces, tabs, carriage returns and line feeds.

* The only variable in `toShown` is `x`; in `toStored` it is `y`. The other letter is an unknown name and the formula does not parse.
  There are no other variables and no constants (no `pi`, no `e`).
* Functions of one argument: `abs`, `sqrt`, `exp`, `ln` (natural logarithm), `log10`, `round`, `floor`, `ceil`. Of two: `min`, `max`, `pow`. A call with the wrong number
  of arguments does not parse. Names are lower case. `round` rounds halves **away from zero** (`round(2.5)` is 3, `round(-2.5)` is -3); this is different from the rule of section 9.7. `pow(a, b)` is `a ^ b`.
  `min` and `max` give not-a-number when either argument is.
* `^` binds more tightly than `*` and `/`, and groups **from the right**: `2^3^2` is `2^(3^2)` = 512. Unary minus
  binds more loosely than `^`: `-2^2` is -4, and the exponent may carry its own minus: `2^-1` is 0.5.
  `a^b` is the power `a` to the `b` for doubles; `0^0` is 1.
* A number is written with a point, never a comma. A number MUST be finite as written
  (`1e999` does not parse). A number such as `5.` and `.5` is allowed; an exponent needs digits.
* No unary plus, no `**`, no implicit multiplication (`2x` does not parse), no comparison, no conditions, no other characters.
  Only ASCII is allowed.
* The text is at most 512 bytes. Nesting is at most 32 levels, counting brackets, function
  arguments, unary minuses and exponents each as one level.
* All arithmetic is IEEE 754 binary64. A result that is not a finite number (division by 0,
  the root of a negative number, overflow) is an **error**: the cell shows an error and the value is never written.
* A formula has no side effects and a reader MUST NOT give it any ability beyond arithmetic.

A formula that does not parse makes its map invalid (the map is left out). **(reader check)**

### 10.2 Typed values

With `toStored` a typed value goes through `toStored`, then is rounded and clamped as in section 9.7. A stored number for which
`toShown` gives no finite value is refused, so a write always shows a number.

### 10.3 A formula without `toStored`

An editor MAY edit such a map only if `toShown` is *steady* over the whole range of stored numbers, and it then finds the stored number
by search. Otherwise the map is read-only. The test, made once for each map:

* The **domain** is every number the storage (or bit field, with its sign) can hold.
* A domain of at most 70000 numbers (8-bit and 16-bit storage, and bit fields) is tried at every number. Every result MUST be
  finite and the shown values MUST be strictly increasing, or strictly decreasing, across the whole domain.
* A larger domain (32-bit, float) is tried at about 4400 numbers: an even spread, the 64 numbers at each end, numbers around 0 (whole numbers), and for floats every power of ten
  and the smallest numbers. Results MUST be finite; for whole numbers the values MUST be strictly monotonic; for floats they MUST
  not turn back (they may stay level, because many floats show as one double), and they MUST NOT all be equal.
* A formula that turns back only between the numbers tried is not caught; since what a cell shows is always computed again from the stored number,
  a wrong guess shows itself and is never hidden.

The search is a bisection of at most 32 steps on the stored number. It stores the nearer of the two numbers
either side of the value asked for in shown terms; a tie goes to the even stored number. A value past either end of the range stores the end and is
reported as clamped. A map that fails the test is read-only; readers that cannot run the test MAY treat every such map as read-only.

### 10.4 The nearest line

A writer MUST write beside every `formula` the line nearest to it, as the map's `factor` and `offset`, so that
a program that cannot evaluate formulas has something to show (it must refuse the file anyway because of `requires`). The line is
the least-squares line `shown = factor x n + offset` through 65 stored numbers `n_k`, `k = 0..64`:

* whole-number storage (or bit field, with its sign): `n_k = round_ties_even(lo + (hi - lo) x k / 64)` where `lo..hi` is the range of stored numbers;
* float storage: `n_k = -1000 + 2000 x k / 64`.

Points whose shown value is not finite are dropped. If fewer than 2 points remain, or all `n_k` are equal, or the slope is not finite or
is 0, there is no line and `factor` and `offset` are what the writer would write without a formula (`factor` MUST still be a number). The two numbers are rounded to
12 significant digits. `preOffset` is 0 and `reciprocal` false (and both left out). The same applies to an axis's `factor` and `offset`.
**A reader that has formulas MUST NOT trust these keys:** it computes the line itself or does not use it.

A conversion that is a straight line (`x * 0.75 - 48`) or a reciprocal (`6000000 / (x + 1)`) and that has no `toStored` SHOULD be written
with `factor`, `offset`, `preOffset` and `reciprocal`, with no `formula` and no `formula` feature in `requires`.

### 10.5 Formulas on axes

`memory` and `embeddedInRow` axes take the same `formula` key with the same rules, and the nearest line is written as the
axis's `factor` and `offset`. `x` is the breakpoint's stored number.

## 11. `valueTables`

Feature `valueTables`. Number-to-text tables that several maps, symbols and fault table columns can share.

```json
{ "id": "gear", "name": "Gear",
  "entries": [ { "from": 0, "text": "Neutral" }, { "from": 1, "to": 6, "text": "Gear {value}" } ],
  "default": "Unknown" }
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `id` | safe identifier | REQUIRED | Unique among the file's tables. |
| `name` | text | empty | |
| `entries` | list | empty | At most 10000. Each: `from` (whole number, 64-bit signed, REQUIRED), `to` (whole number or `null`, not below `from`), `text` (REQUIRED, not blank), `colour` (`#` and six hex digits: red, green, blue, or `null`), `tooltip` (text or `null`, one line without control characters, not blank, at most 1024 bytes). |
| `default` | text or `null` | none | Shown when no entry matches. Not blank when present. |

* `from` alone is one number; `from` and `to` are a range, both ends included. The **first matching entry wins**.
* The number looked up is the stored number the way the map reads it: signed if the map is signed, the bit field's number for a bit field.
* `colour` and `tooltip` are for showing a value the entry names: a program that shows cells in colour uses the first and shows the second when the cell is pointed at.
  They never change a value or its text. A reader that does not use them SHOULD keep them. `default` has neither.
* `{value}` in a text is replaced by the stored number, written as a whole number without a point (`4`, not `4.0`). This applies to `default` and `tooltip` as well.
* A text typed by a person names a number as follows: the first entry whose text equals it (a range gives its first number) or, for a text with `{value}`, the number typed in its place,
  if that entry has it and the number shows as that text. A number that would show as something else (an earlier entry or the default takes it) is not given.
  The comparison ignores case and spaces at both ends.
* A file has at most 1000 tables. A table that no map names is still part of the file and counts as the feature.
* **(reader check)** A map, symbol or fault table column that names a table the file does not have makes the **whole file** unreadable.
  Table identifiers are unique; a table that is not valid (blank text, `to` below `from`, a `colour` or `tooltip` not as above, too many entries, a bad identifier) makes the whole file unreadable.

## 12. `symbols`

Feature `symbols`. Named addresses that are not maps: RAM variables, measurement channels and any single value worth a name.

```json
{ "id": "nmot_w", "name": "Engine speed", "kind": "ram", "cpuAddress": 3489661234,
  "storage": "u16HiLo", "factor": 0.25, "unit": "1/min", "precision": 0 }
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `id` | safe identifier | REQUIRED | Unique among the file's symbols. |
| `name` | text | REQUIRED | Not blank. |
| `description` | text | empty | |
| `kind` | `ram` or `file` | REQUIRED | `ram`: an address of the processor's RAM, never read from the file. `file`: one value in the file. |
| `cpuAddress` | u64 | | REQUIRED for `ram`, and MUST be absent (or `null`) for `file`. |
| `address` | u64 | | REQUIRED for `file` (a file offset), and MUST be absent (or `null`) for `ram`. |
| `storage` | storage type | REQUIRED | Any storage type of section 9.2. A `bits` field needs a whole-number type. |
| `signed` | boolean | false | |
| `bits` | bit field or `null` | none | As on a map; MUST fit the storage. |
| `factor` | number | 1 | Shown = stored x `factor` + `offset`. Finite and not 0 unless there is a `formula`. |
| `offset` | number | 0 | |
| `unit` | text | empty | |
| `precision` | u8 or `null` | automatic | |
| `formula` | formula or `null` | none | As on a map (section 10). |
| `valueTable` | safe identifier or `null` | none | A table of the file. |

A symbol has no `preOffset` and no `reciprocal`. A `file` symbol is read and set exactly as a 1 x 1 map is (section 9.6 and 9.7); its bytes MUST lie inside the file. A
`ram` symbol has no bytes in the file: a program never reads or writes it and shows no value. If `memory.ram`
lists ranges, a program MAY say whether the address lies inside one; this is a note, not an error, since a definition may be
incomplete. A symbol has no `elementId` in a `.ltdef`.

**(reader check)** Symbol identifiers are unique and safe; a symbol that is not valid by the rules above makes the whole file unreadable, except that a `file` symbol whose bytes are not
inside the file is **left out** (section 15.4); any `inputs` of a map that named it are cleared and the map is kept. A map's `inputs` that name
a symbol that is not in `symbols` refuse the whole file. A symbol's `valueTable` that is not in the file refuses the whole file. At most 10000 symbols.

## 13. `faultTables`

Feature `faultTables`. The tables that hold fault codes (DTCs) and the per-fault settings beside them. A fault table has a number of faults and a list of columns; entry
*i* of every column belongs to fault *i*.

```json
{ "id": "dfes", "name": "Fault codes", "count": 1638,
  "columns": [
    { "name": "OBD code", "role": "code", "address": 2749104, "storage": "u16HiLo", "codeFormat": "obd" },
    { "name": "Class", "role": "class", "address": 2641786, "storage": "u8" } ] }
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `id` | safe identifier | REQUIRED | Unique among the file's fault tables. |
| `name` | text | REQUIRED | Not blank. |
| `count` | whole number 1..100000 | REQUIRED | The number of faults. |
| `columns` | list, 1 to 64 | REQUIRED | The columns. |

Column keys:

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | text | REQUIRED | The column heading. Not blank. |
| `role` | `code`, `customerCode`, `class`, `mask`, `enable`, `inhibit`, `other` | `other` | What the column holds. |
| `address` | u64 | REQUIRED | File offset of fault 0's first entry. |
| `storage` | integer storage type | REQUIRED | No floats. |
| `signed`, `bits` | | false, none | As on a symbol. |
| `stride` | u64 at least 1, or `null` | `width x perFault` | Bytes from one fault's first entry to the next fault's. |
| `perFault` | whole number 1..16 | 1 | Entries per fault in this column (for example 4 where each fault path has four codes). |
| `codeFormat` | `obd` or `raw`, or `null` | `raw` | Only on `code` and `customerCode` columns. `obd` needs 16-bit storage and no `bits`. |
| `valueTable` | safe identifier or `null` | none | A table of the file naming the column's numbers; its text is shown first. |

**Addressing.** Entry `e` (0 to `perFault - 1`) of fault `r` (0 to `count - 1`) is at file offset

```text
address + r x stride + e x width
```

where `width` is the width of `storage`. Columns laid back to back (Bosch) simply have their own addresses. Faults kept as one record each are columns
that share a `stride` equal to the record size and differ in `address`. **(reader check)** All the column's bytes from the first entry to the end of the last entry of the last fault
(without arithmetic overflow) MUST lie inside the file; a table with any column outside the file is **left out** (section 15.4).

**The OBD spelling.** For `codeFormat` `obd` the 16 bits are read as one number, in the byte order of the storage. Bits 15-14 give the letter (0 `P`, 1 `C`, 2 `B`,
3 `U`), bits 13-12 the first digit (0 to 3), and the other 12 bits three hexadecimal digits in capital letters:

| Value | Code |
|---|---|
| `0x0401` | `P0401` |
| `0xC100` | `U0100` |
| `0x0A12` | `P0A12` |
| `0x4123` | `C0123` |

Every one of the 65536 values has exactly one spelling. A program that parses a typed code MUST accept either case and exactly five characters, with a first digit 0 to 3.
`raw` shows `code` and `customerCode` columns, and `mask` columns, as `0x` and the hexadecimal digits, and every other role in decimal.

**Roles and "switching a fault off".** The roles are labels for people. A program MAY offer to switch a fault off by setting every entry of the fault's `enable` and `class` columns to 0, previewing every cell it would change; it MUST NOT say
that the fault is disabled in the control unit, only which cells of the file it changed. Codes and masks are never touched by such an offer.

**(reader check)** Table identifiers are unique and safe; `count`, the number of columns, the `perFault` and `stride` ranges, the `codeFormat` rules and the `valueTable` references (a missing table refuses the whole file) are
checked. A table that breaks them makes the whole file unreadable. At most 100 tables. A fault table has no `elementId` in a `.ltdef`.

## 14. `patches`

Named sets of byte changes that can be applied to the file and taken off again.

```json
{ "patchId": "immo-off", "name": "Immobiliser off", "description": "",
  "entries": [ { "address": 768, "original": [1, 2], "patched": [0, 0] } ] }
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `patchId` | safe identifier | REQUIRED | Unique among the file's patches. |
| `name` | text | REQUIRED | |
| `description` | text | empty | |
| `entries` | list | REQUIRED | At least one run. |

A run has `address` (u64, REQUIRED), `patched` (REQUIRED, **a list of whole numbers 0 to 255**, at least one) and `original` (a list of the same kind, default empty). The bytes are lists of numbers,
**not hexadecimal text**. `original` is what the patch expects to find (and puts back when it is taken off); when it is empty the definition does
not say. When given it MUST have the same length as `patched`. Runs MUST NOT overlap and every run MUST lie inside the file. A patch that breaks a rule is **left out** (section 15.4), except that a patch whose `patchId` is not safe or is repeated refuses the whole file.
A patch has no `elementId` in a `.ltdef`.

## 15. Reading a file

### 15.1 Order of checks

A reader that follows this order produces the same refusals as the reference implementation (the messages are not part of this specification):

1. Section 4.1, rules 1 to 6.
2. The structure: every key of the types and with the required keys given above. A map or a patch that cannot be read at all (a required key missing, a key of the wrong type, a whole-number key written
   with a fraction) refuses the **whole file**, naming the map or patch. So does any other object with a missing required key or a wrong type.
3. The target is chosen (section 7.1); the file is refused if none can be.
4. `memory` (section 8) and `target.checks` (section 7) are checked.
5. Identifiers and references: `definition.id`, the identifiers of the patches (safe and unique), of the maps (unique), of the value tables, symbols and fault tables (unique and safe) and
   all the references (`valueTable` of a map, symbol or column; `inputs` of a map) are checked, and then the value tables, symbols and fault tables themselves (section 15.2).
   Language codes are checked.
6. A map whose identifier is not a safe identifier refuses the whole file.
7. Each map is checked for validity (section 9.8), each symbol and fault table against the file's length, and each patch; the ones that fail are left out (section 15.4).

### 15.2 What refuses the file

The file is refused when any of these holds: not UTF-8 or not JSON; the container rules of 4.1; a missing required key or a key of the wrong type anywhere;
`definition.id` present and not safe; no target can be chosen; a check that is not hexadecimal bytes;
overlapping `memory`; a duplicated or unsafe map, patch, value table, symbol or fault table identifier; a value table that is not valid;
a map, symbol or fault column naming a `valueTable` that does not exist; a map's `inputs` naming a symbol that does not exist; a symbol or fault table that is not valid (other than the cases of 15.4);
a language code that is not valid; a file larger than the file size limit of section 17 (refused before it is read), or more maps, folders or patches than that section allows, a patch with more runs than it allows, or a
name, author, revision, description, licence, folder path or patch name or description longer than it allows. A limit on one map's own texts or lists makes that map not valid (9.8) and it is left out (15.4), it does not refuse the file.

### 15.3 What a reader MUST NOT do

A reader MUST NOT read part of a file it refuses, MUST NOT run or open anything named in text, and MUST NOT apply a definition marked
"different file" without the user deciding.

### 15.4 What is left out

A reader that has read the rest of the file leaves out, and reports to the user (the name and a reason), each: map that is not valid (9.8); `file` symbol whose bytes are not
inside the file; fault table with a column not inside the file; patch that is not valid. This lets a definition made on a larger file be used on a smaller one with the maps
that fit. The remaining maps keep their order.

## 16. Writing a file

A writer:

1. MUST write the rules of sections 3 to 14 (a file it writes MUST pass its own reader), and `format` and `formatVersion`. The version is always 1.2, whatever the file uses.
2. MUST write `requires` with exactly the features it uses (section 4.2), and SHOULD write the list in that order. A writer exporting to another definition format that cannot represent reversed stored rows MUST refuse the export and explain the unsupported layout.
3. MUST write whole-number keys as whole numbers.
4. MUST write a `target.length` and, when it knows the file, `target.sha256`. It MUST NOT guess any other target key.
5. MUST write the nearest line beside a formula (10.4), and MUST NOT write `elementId` or `potential`.
6. SHOULD omit keys that have their default value, and SHOULD write times as `YYYY-MM-DDTHH:MM:SSZ`.
7. MUST give every map a `mapId` that is not used by another map of the file, and SHOULD NOT change a map's identifier when it exports the same definition again.
8. SHOULD write `writtenBy`, `exportedAt` and `definition.id`.
9. MUST check the limits of section 17 before writing, and SHOULD check that the maps lie inside the target length.

## 17. Limits

| What | Limit |
|---|---|
| Cells of one map (`columns` x `rows`) | 65536 |
| Cell or row stride | 65535 |
| Value tables in a file | 1000 |
| Entries in a value table | 10000 |
| `tooltip` of a value table entry | 1,024 bytes |
| Symbols in a file | 10000 |
| Fault tables in a file | 100 |
| Columns of a fault table | 64 |
| Faults (`count`) of a table | 100000 |
| Entries per fault (`perFault`) | 16 |
| Formula length | 512 bytes |
| Formula nesting | 32 |
| Identifiers | 64 characters |
| Language code | 2 to 12 characters |
| Domain tried in full for a formula without `toStored` | 70000 numbers |
| Size of a file | 128 MiB (134,217,728 bytes) |
| Maps in a file | 200,000 |
| Folders in a file | 100,000 |
| Patches in a file | 10,000 |
| Runs in one patch | 100,000 |
| `valueTexts` of one map | 10,000 |
| Translations (languages) of one map | 64 |
| Name, symbol, unit, `mapId`, text of a number, translated name, pack name, author, revision | 1,024 bytes |
| Folder path | 4,096 bytes |
| Description, comment, licence, translated description | 65,536 bytes |

The limits are generous: nothing a conforming writer produces is near them (a definition of tens of thousands of maps is a few tens of MiB). They are the same in every conforming reader, so that
a file is read or refused alike everywhere. Text lengths count bytes of UTF-8. Texts not listed (the texts inside value tables, symbols and fault tables) are bounded by the size of the file alone.

A reader MUST refuse a file larger than the size limit **before it reads it** (from the length the file system gives, and again from the bytes it has read, for a source that has no length), MUST refuse a
file with more maps, folders, patches or runs than the limits above, and MUST NOT allocate memory in proportion to a number in the file before it has checked it against the limits above or the file's length.

## 18. Conformance

A **conforming writer** produces only files that satisfy sections 3 to 14 and 16. A **conforming reader** of format 1.2 implements section 4 and, for what it reads, sections 5 to 15,
including all five features, with the limits of section 17. A reader that implements only a part of the features is a conforming reader of the files that do not require the rest: it
MUST refuse the others (4.1). A **conforming validator** applies every rule marked MUST in this document, with the reader checks.

This document describes what the reference implementation (LlandowEditor) reads and writes. Where the two were found to differ while this document was written, the document was changed to match the implementation; a later difference is a bug in one of them and is reported as described in [../README.md](../README.md).

The examples in [examples/](examples) and [examples/invalid/](examples/invalid/README.md) are a test suite: a reader MUST read each file of `examples/` (the ones without `invalid` in the path) as a valid file, and each file in
`invalid/` MUST be refused or have its item left out as the manifest says.

## 19. Security considerations

* A definition file is **untrusted input**. It names addresses and sizes; a reader MUST check every one against the file it is applied to before touching a byte,
  and MUST do so without arithmetic overflow (`address + size` can wrap). The rules of 9.8, 13, 12 and 14 are those checks.
* A file may be built to use a lot of memory or time: a map of 65536 cells costs little, but a file may hold many maps, value tables of 10000 entries, patch runs and
  strings. A reader MUST bound the file's size and the lists and texts in it by the limits of section 17, and MUST do so before it allocates. Every multiplication and addition of numbers
  taken from the file (an address and a size, `columns` x `rows` x width, a patch run's address and length) MUST be checked for overflow, in the reader's widest type first.
* JSON nesting is bounded by the reader. A reader MUST limit the depth of nesting it parses (the reference implementation uses 128, the default of its JSON library) and MUST NOT recurse
  on the structure of the file in any other way: folders are flat `/`-separated texts, not a tree of objects.
* Names that become file names. `definition.name` and any other text of a definition is a label. A program that writes a definition to disk under a name made from it (for
  example "export this pack") MUST make the name from letters, digits, spaces, `-` and `_` only, MUST NOT let it be empty, be longer than a file name allows, or be a name
  the operating system keeps for a device (`CON`, `PRN`, `AUX`, `NUL`, `COM0` to `COM9`, `LPT0` to `LPT9`, with or without an extension), and MUST NOT use a path the file names.
  A pack called `..\..\x` becomes `______x`, and one called `CON` becomes `_CON`.
* A float cell is never written a value that is not a finite number: a reader that edits maps MUST refuse a NaN or an infinity for a `f32` map, and for a stored number that no
  value maps to (a reciprocal at its pole), as it refuses an error cell of a formula (9.7).
* Formulas are evaluated by the reader on every cell it shows. The language has no loops, no variables other than `x` or `y`, and no calls other than the functions listed, and its text
  and nesting are bounded, so the cost is bounded; a reader MUST NOT extend it with anything that has effects, and MUST implement the length and depth limits so that
  parsing cannot overflow a stack.
* Text fields (names, descriptions, comments, `source`) are for display. A reader MUST NOT treat them as markup, a path or a command; a program that shows them in a web view MUST escape them.
  `fileName` in `source` is a label, not a place to read.
* `target.sha256` and `checks` say which file the definition was made for. They are not a signature: anyone can write a file with any hash. A definition from an unknown source can place a
  map where it will mislead the person using it, or a patch that changes bytes; a reader MUST show what a patch will change before applying it, and MUST NOT apply a patch to a file the definition does not fit
  without the user deciding.
* Writing a definition file reveals what it contains: `target` can hold part numbers and a hash of the file; a writer SHOULD let the user see and remove them.
* A reader that stores definitions under their `definition.id` or `mapId` as file names MUST first check that they are safe identifiers (the format guarantees it only after the checks above).

## 20. Change log

| Version | Date | Change |
|---|---|---|
| 1.2 (one version written) | 2026-12-22 | Every file is written as 1.2, whatever it uses. Files of version 1.0 and 1.1 are read as before. |
| 1.2 | 2026-12-22 | Added the optional `colour` and `tooltip` to the entries of value tables (section 11). Readers of 1.0 and 1.1 ignore them. |
| 1.1 | 2026-12-14 | Added `rowsReversed` for stored row order independent of Y breakpoints. Files using it require the feature in section 4.2. Ordinary maps still export as 1.0. |
| 1.0 (limits and checks, same format) | 2026-12-12 | No change of the format or of what a writer produces. The rules a reader applies were made exact where this document had left them open or had been looser than the reference implementation: section 17 now gives limits for the size of a file, maps, folders, patches, runs, texts and lists; 9.5 and 9.8 require a `fixed` axis to list exactly as many finite values as the map has columns or rows; 9.8 requires the farthest byte of a map to be computed with checked arithmetic; section 19 adds the rules for names made into file names, JSON depth and float cells. **Files that were valid under the earlier text and are now refused or left out:** a map whose `fixed` axis lists a different number of values than the map has columns or rows (left out; before, missing values read as not-a-number); a map with a text, list or `folder` over the limits (left out); a file over 128 MiB or with more than 200,000 maps, 100,000 folders, 10,000 patches or 100,000 runs in one patch, or with a pack-level text over its limit (refused). A file written by a conforming writer is not affected. |
| 1.0 | 2026-12-12 | First published specification. Describes the format as the reference implementation reads and writes it, including: the exact expression language and its limits; value tables, symbols and fault tables; patches written as lists of numbers; the rules for what is refused and what is left out. Earlier unpublished drafts of the format used `.ltpack.json`; they are not covered. |

Compatibility policy: a change that an older reader of the same major version could misread raises `major`. Adding keys that an older reader can ignore raises `minor`. Adding a feature that changes how existing
keys are read adds a `requires` name. See [../README.md](../README.md) for how to propose a change.

## 21. Test vectors

Conversions (all arithmetic in binary64). These values are exact, so every reader gets the same digits.

| Map | Bytes at the cell | Stored `n` | Shown |
|---|---|---|---|
| `u16LoHi`, `factor` 0.25, `offset` -10 | `34 12` | 4660 | 1155 |
| `u8`, `signed`, `factor` 0.5 | `FE` | -2 | -1 |
| `u16HiLo`, `reciprocal`, `preOffset` 1, `factor` 6000000 | `00 63` | 99 | 60000 |
| `u16HiLo`, `bits` offset 4 width 2 | `00 30` | 3 | 3 (`factor` 1) |
| `u16HiLo`, `bits` offset 4 width 2, `signed` | `00 30` | -1 | -1 |

Storing a shown value in the map `u16LoHi`, `factor` 0.25, `offset` -10:

| Shown value | `(v - offset) / factor` | Stored |
|---|---|---|
| 1155.1 | 4660.4 | 4660 (bytes `34 12`) |
| 1155.125 | 4660.5 | 4660 (tie to even) |
| 1155.375 | 4661.5 | 4662 (tie to even) |
| 20000 | 80040 | 65535, clamped |

Formulas (`x` has the value shown on the right):

| `toShown` | `x` | Result |
|---|---|---|
| `-2^2` | any | -4 |
| `2^3^2` | any | 512 |
| `2^-1` | any | 0.5 |
| `10 / 4` | any | 2.5 |
| `round(x)` | 2.5 | 3 |
| `round(x)` | -2.5 | -3 |
| `min(3, x) + abs(-2)` | 4 | 5 |
| `1 / x` | 0 | error |
| `x +` | | does not parse |
| `2x` | | does not parse |
| `x / 4 - 40` | 200 | 10 |

Layout (section 9.3): `u16LoHi`, `address` 0x100, `cellStride` 2, 3 columns, 2 rows: shown cell (1, 1) is at 0x110 row-major and 0x10C column-major.

Nearest line: `toShown` `x * 2 + 1` over `u8` gives `factor` 2 and `offset` 1.

OBD: `0x0401` is `P0401`, `0xC100` is `U0100`, `0x4123` is `C0123`, `0x8001` is `B0001`.

Files: [examples/example-maps.ltdef](examples/example-maps.ltdef) uses every feature; [examples/minimal.ltdef](examples/minimal.ltdef) the least; [examples/minimal-by-script.ltdef](examples/minimal-by-script.ltdef)
was made by [../tools/make_minimal_ltdef.py](../tools/make_minimal_ltdef.py) from [../tools/sample.bin](../tools/sample.bin), and
[examples/invalid/](examples/invalid/README.md) holds one file for each rule that refuses a file or leaves a map out.
