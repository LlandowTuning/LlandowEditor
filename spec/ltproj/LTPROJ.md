# The `.ltproj` project folder format

Project format number 1. Version index schema 2 (1 is read). Pack file schema 4 (1 to 3 are read). Attachment list schema 2 (1 is read). Specification text licensed under CC BY 4.0 (see
[../LICENSE.md](../LICENSE.md)). The schemas, examples and tools beside this file are MIT
licensed. Anyone may write or read projects in this format without a licence or a fee.

## Contents

1. [Introduction](#1-introduction)
2. [Conventions and terms](#2-conventions-and-terms)
3. [The folder](#3-the-folder)
4. [Rules common to all files](#4-rules-common-to-all-files)
5. [The project format number](#5-the-project-format-number)
6. [`project.json`](#6-projectjson)
7. [`summary.json`](#7-summaryjson)
8. [`versions/versions.json`](#8-versionsversionsjson)
9. [The first import and version files (`.ltv`)](#9-the-first-import-and-version-files-ltv)
10. [Rebuilding a version](#10-rebuilding-a-version)
11. [The journal](#11-the-journal)
12. [Packs](#12-packs)
13. [The other files](#13-the-other-files)
14. [Backups and resizing](#14-backups-and-resizing)
15. [Opening a project](#15-opening-a-project)
16. [Writing a project](#16-writing-a-project)
17. [Writing a project from scratch: a recipe](#17-writing-a-project-from-scratch-a-recipe)
18. [Selection files (`.ltsel`)](#18-selection-files-ltsel)
19. [Conformance](#19-conformance)
20. [Security considerations](#20-security-considerations)
21. [Change log](#21-change-log)

## 1. Introduction

A `.ltproj` project is a **folder** that holds one vehicle's binary files (called
**elements**), every saved **version** of each of them, the edits made since the last
saved version, the map definitions (**packs**) the user works with, and notes.
It is the unit a tuner keeps, copies and backs up.

The format is designed so that:

* the first import of every file is kept byte for byte and never changed;
* every version can be rebuilt from the files and checked against a SHA-256;
* a crash at any time loses at most the edit being written;
* a program that does not know a file leaves it alone;
* a project can be read with a JSON parser, a SHA-256 function and a few dozen lines of code.

The map definitions of one binary can also be exchanged on their own, in a
`.ltdef` file ([../ltdef/LTDEF.md](../ltdef/LTDEF.md)). Packs inside a project use the same map model.

## 2. Conventions and terms

The key words MUST, MUST NOT, REQUIRED, SHALL, SHALL NOT, SHOULD, SHOULD NOT,
RECOMMENDED, MAY and OPTIONAL are to be interpreted as in RFC 2119 and RFC 8174 when, and
only when, they appear in capitals.

A **reader** is a program that opens a project to look at it, a **writer** one that changes it
(a program can be both). A **third-party writer** is any program that creates or changes
projects without being the reference implementation. A **whole number** is a JSON number
written without a fraction or exponent; the types **u8, u32, u64** are whole numbers from 0 to 255, 4294967295 and
18446744073709551615 (a writer whose numbers are doubles SHOULD NOT write values above 9007199254740991). A **safe
identifier** is text of 1 to 64 characters, each one of `A-Z a-z 0-9 - _`. **SHA-256** is the digest of FIPS 180-4, written as 64 lower-case
hexadecimal digits. A **UTC time** is written `YYYY-MM-DDTHH:MM:SSZ` by writers; readers MUST NOT refuse a file for the form of a time.

## 3. The folder

```text
Golf 2.0 TDI.ltproj/
  project.json                           manifest; written last        ESSENTIAL
  elements/<elementId>.bin               first import of each file     ESSENTIAL
  versions/versions.json                 the version tree              ESSENTIAL
  versions/<versionId>/<elementId>.ltv   one saved version of one file ESSENTIAL (every version but the first import)
  packs/packs.json                       pack order, enabled           ESSENTIAL
  packs/<packId>.json                    one pack of map definitions   ESSENTIAL (one for each entry of packs.json)
  comments.json                          notes and markers             ESSENTIAL
  working/journal                        edits not saved as a version  ESSENTIAL when present (never delete)
  working/journal-<id>                   additional draft journal      ESSENTIAL when named in the version index
  summary.json                           a copy of what a list shows   DERIVED (rebuilt when missing or stale)
  bookmarks.json                         numbered places               OPTIONAL
  view.json                              how the user last looked      OPTIONAL
  identity.json                          what identification said      OPTIONAL
  version-identity.json                  the same, per imported version OPTIONAL
  diagnostics.json                       DTC tables by element and image OPTIONAL
  checksums.json                         checksum blocks, evidence     OPTIONAL
  map-flags.json                         maps flagged to check or done OPTIONAL
  map-joins.json                         maps joined as one table      OPTIONAL
  receipts.json                          one record per export         OPTIONAL
  version-details.json                   output, torque, comments      OPTIONAL
  attachments/attachments.json           linked files                  OPTIONAL
  attachments/<attachmentId>/<fileName>  a linked file                 OPTIONAL
  backups/resize-<time>/                 files before a resize         KEEP
  .lteditor/lock                         writer lock                   CACHE
  .lteditor/versions/<versionId>/<elementId>.bin   rebuilt versions    CACHE
```

* **Essential**: without it the project is incomplete or its data is lost. A reader refuses a project without the
  essential files. `working/journal` may be absent, indicating no unsaved edits, unless `workingDrafts` names it.
* **Derived**: can be rebuilt from essential files. `summary.json` is the only one.
* **Optional**: a project is complete without it, and a program MUST keep it when it copies or changes a project, unless it changes what the file describes.
* **Keep**: the user's way back. A program MUST NOT delete backups.
* **Cache**: the whole `.lteditor` folder is safe to delete. It is not part of the project and a program copying a project SHOULD leave it out.

Names are exactly as shown (lower and upper case). A program MUST ignore files and folders it does not know,
and MUST NOT delete them. A folder is a project when `project.json` exists; a folder with `elements`, `versions` or `working` but no `project.json` is a project whose creation was
never finished and MUST NOT be opened as a project.

The first import of each element is read-only on disk (a writer SHOULD set the read-only attribute when it creates the file) and is never modified (except by a resize, section 14).

## 4. Rules common to all files

* Every `.json` file is **UTF-8 JSON, one object, no byte order mark**. A writer MUST NOT write a byte order mark: the reference implementation does not skip one, so a file that starts with one is not valid JSON to it. A writer SHOULD indent
  with two spaces and end the file with a line feed; LF line endings are RECOMMENDED. Nothing depends on white space or key order.
* **Unknown keys are ignored** in every object of every file, at every depth, and a program that rewrites a file SHOULD keep the keys it does not know.
* Key names are camelCase.
* Every `.json` file of a project carries `schemaVersion` (section 5). A writer MUST write it as the first key.
* **Identifiers**: project, element, region, version, pack, map, note, attachment and receipt identifiers are text. Identifiers that become file or folder names
  (`elementId`, `regionId`, `versionId`, `packId`, `mapId`, `patchId`; and, for attachments, `attachmentId`) MUST be safe identifiers, and a reader MUST refuse a project in which they are not.
  A **safe identifier** is 1 to 64 characters, each one of `A-Z a-z 0-9 - _` (so it has no separator, no dot, no colon), and **is not a name Windows keeps for a device**: `CON`, `PRN`, `AUX`, `NUL`, `COM0` to `COM9`,
  `LPT0` to `LPT9`, `CONIN$` and `CONOUT$`, in any case (a file called `con` cannot be made on Windows, and opening it can reach the console). The reference implementation writes 32 hexadecimal digits for identifiers it creates; any safe identifier is valid.
* **File names** that come from a file (the `fileName` of an attachment, and each part of a `file` in a backup record) MUST be **one plain file name**: not empty, at most 255 bytes of UTF-8, with no `/` or `\`, no `:` (a drive or a data stream),
  no control character and none of `<` `>` `"` `|` `?` `*`; not `.` and not starting with `..`; not ending with a dot or a space; and not a device name as above, with or without an extension (`NUL.txt` is `NUL`). A reader MUST refuse what breaks this
  and MUST NOT repair it.
* **Hashes** are SHA-256 over bytes (never over text). **Lengths** are in bytes.
* **Whole-number keys** MUST be written as whole numbers (`1024`, not `1024.0`, not `1.024e3`).
* Times are UTC and informative.

## 5. The project format number

The project format number is **1**. It is the value of `schemaVersion` in every project JSON file except
`versions/versions.json`, which has schema number **2** (section 8), individual `packs/<packId>.json` files, which have schema number **4** (section 12), and `attachments/attachments.json` and `bank-groups.json`, which have schema number **2** (section 13). A writer always writes these numbers. The project number also appears in the header of every
`.ltv` file and of the journal, and in every backup record. (The `.ltdef` format and the `.ltsel` format have their own numbers.)

The rule for reading it is the same for every file:

* **missing, 0, not a whole number** (a text, `1.0`, `null`): the file is **invalid**. There is no "missing means current".
* **larger than the reader's number**: the file came from a newer program. It MUST NOT be overwritten, deleted or half read.
* **smaller than the lowest number this document gives for the file**: the file came from an older program. It is not supported: a reader refuses it, says so, and MUST NOT overwrite it. An older essential file means that the project does not open.
* **A number this document gives for the file** is read as this document specifies. The lower numbers are 1 for the version index, 1 to 3 for a pack, 1 for the attachment list and 1 for the bank groups. Each is the current shape with something left out, as sections 8, 12 and 13 say. A reader MUST refuse a file whose number is too low for what it holds. The [schemas](schema) describe only what a writer writes.

What a reader does when a newer or invalid file is found depends on the file:

| File | Missing `schemaVersion` or 0 | Newer than the reader |
|---|---|---|
| `project.json`, `versions/versions.json`, `packs/packs.json`, pack files, `comments.json`, `bookmarks.json` | The project does not open | The project does not open; nothing is written |
| `summary.json` | Derived again from the other files | The project does not open (a writer would replace it) |
| Journal header | Its draft does not open | Its draft does not open |
| `.ltv` header | That version cannot be rebuilt | That version cannot be rebuilt; the file is not touched |
| `backups/*/backup.json` | The project does not open | The project does not open (what to put back is unknown) |
| `view.json` | Ignored (default view); a later change may replace it | Ignored; **never written** while newer |
| `identity.json` | Not read; a later identification may replace it | Not read; **never written** while newer |
| `version-identity.json` | Not read, and not replaced | Not read; **never written** while newer |
| `diagnostics.json`, `checksums.json`, `version-details.json`, `receipts.json`, `attachments/attachments.json`, `bank-groups.json` | Error when the file is used; writes refused | Error when used; **never written** while newer |
| `map-flags.json` | Not read (no map shows a flag); writes refused | Not read; **never written** while newer |
| `map-joins.json` | Error when the file is used (no join is offered); writes refused | Error when used; **never written** while newer |

An optional file from a newer program never stops a project from opening. A reader SHOULD list such files for the user.

There is no conversion of older files: one with a lower number is read as it is, and gets the current number when it is next written. Number 1 is the first project format number.

## 6. `project.json`

The manifest. It is **written last** when a project is created, and it identifies a folder as a project.

| Key | Type | Meaning |
|---|---|---|
| `schemaVersion` | whole number | REQUIRED. 1. |
| `projectId` | safe identifier | REQUIRED. The project's identifier. |
| `name` | text | REQUIRED. |
| `createdAt` | UTC time text | REQUIRED. |
| `createdBy` | `{ "app": text, "version": text }` | REQUIRED. The program that created the project. Never changes. |
| `writtenBy` | `{ "app": text, "version": text }` | REQUIRED. The program that last saved `project.json`. Refreshed every time it is saved. |
| `elements` | list | REQUIRED, at least one. The files. |
| `cpuProfile` | object or `null` | Optional. `{ "name": text, "pointerWidth": u8, "byteOrder": "big" or "little", "source": "user" or "identification" }`, all four required inside it. |
| `clientRecordId` | UUID text | Optional stable link to the client directory in the library root. Separate from editable client and job text. |
| `properties` | object of text | Default empty. Free text details (make, model, VIN, notes, ...). See below. Empty values SHOULD NOT be stored. |
| `settings` | object | Default empty. Free settings, any JSON values. |

`createdBy` and `writtenBy` are information only: a reader MUST NOT accept or refuse a file because of them. A third-party writer writes its own name and version (section 16.5).

Each **element**:

| Key | Type | Meaning |
|---|---|---|
| `elementId` | safe identifier | REQUIRED. Unique in the project. |
| `name` | text | REQUIRED. For example `Flash`. |
| `length` | whole number | REQUIRED. 1 to 67108864 (64 MiB). Every version of the element has this length (section 8). |
| `sha256` | SHA-256 | REQUIRED. Of the bytes of `elements/<elementId>.bin`, the first import. |
| `regions` | list | REQUIRED, may be empty. Parts of the element's address space. |

Each **region**: `regionId` (safe identifier), `kind` (`Flash`, `Calibration`, `Code`, `Ram`, `CalRam`, `Eeprom`, `CpuInternal`, `Io` or `Other`; capital first letter as shown), `start` (u64: the
logical address of the region's first byte), `length` (u64, at least 1) and `backing`: `{ "type": "image", "offset": N }` (the region's bytes are in the element, from file offset `N`) or `{ "type": "none" }`
(RAM, I/O, gaps: no bytes). All five keys are REQUIRED. A reader MUST refuse a project in which an image-backed region does not lie inside its element (`offset + length` at most the element's `length`, without overflow), in which `start + length` overflows,
or in which two regions of one element overlap in `start .. start + length`. A reader refuses an element that has `length` 0 or above 64 MiB and a project with no element or with a repeated or unsafe `elementId`
or `projectId`.

`properties` keys the reference implementation uses (all optional text; a program MAY use others): `vehicleType make model series buildYear vin licencePlate`; `engineCode engineType displacement outputPs outputKw torqueNm transmission`;
`use ecuMaker ecuModel ecuHardware ecuSoftware ecuSoftwareVersion ecuVehicleNumber processor`; `clientName clientNumber`; `notes`.

## 7. `summary.json`

A copy of what a project list shows, so that a list need not open every project. It is **derived**: a writer rewrites it whenever the name, the properties or the versions change, and a reader that finds it
missing or unreadable derives the same content from `project.json` and `versions/versions.json`. It is never the source of anything.

Keys: `schemaVersion`; `projectId`, `name`, `createdAt` (as in `project.json`); `modifiedAt` (when the summary was written); `properties` (as in `project.json`); `elements` (list of `{ "elementId", "name", "length" }`); `versionCount` (whole number);
`originalVersionId`; `versions` (default empty: list of `{ "versionId", "parentId" (text or null), "name", "notes" (default empty), "createdAt" }`).

In the summary, `parentId` identifies the displayed parent. It is `null` for the storage root and for each version marked `displayRoot` in the version index.

A summary is **stale** when its `projectId`, `name`, `properties`, `versions` or `versionCount` differ from what they derive; a writer rewrites a stale one when it opens the project. A summary may be missing in a project made by a third-party writer.

## 8. `versions/versions.json`

The version tree. Each **version** is one saved state of **every** element.

| Key | Type | Meaning |
|---|---|---|
| `schemaVersion` | whole number | REQUIRED. Written as 2 ([schema](schema/versions-2.schema.json)). 1 is the same without `workingDrafts`; a reader MUST refuse 1 with entries in that list. |
| `originalVersionId` | text | REQUIRED. The version that counts as "the original" (it can be moved to another version by the user). MUST name a version. |
| `originalHistory` | list | Default empty. Every move of the original marker, oldest first: `{ "at": time, "previousVersionId": text or null, "versionId": text }`, all three required. |
| `workingBaseVersionId` | text | REQUIRED. The saved base of the draft to load by default. MUST name a version. |
| `workingDrafts` | list | Default empty. Each entry contains `versionId` and `journal` as defined below. |
| `versions` | list | REQUIRED. |

Without `workingDrafts` there is one working copy, based on `workingBaseVersionId`, and one implicit journal,
`working/journal`. With entries, the project has independent working copies under the same writer lock. Every
`workingDrafts` entry MUST then name a different saved `versionId` and
a different `journal` file in `working/`. One entry MUST name `workingBaseVersionId`. A journal name MUST
be `journal` or `journal-` followed by exactly 32 lowercase hexadecimal digits. Each file MUST be a plain,
non-empty file. Its optional interrupted-edit marker appends `.pending` to that file name.

Switching between loaded working copies does not require writing the index. A writer MUST persist a new
journal header before atomically publishing its entry in the index, and MUST publish the entry before
acknowledging edits to the draft. Saving a draft creates a child of its base and moves just that entry to
the new child in the same index update, retaining its journal name. A writer MUST preserve every other
draft. It MUST NOT delete a draft's base or resize the project with multiple drafts present.

Each **version**: `versionId` (safe identifier), `parentId` (a `versionId` or `null`), `name` (text), `notes` (text, default empty), `state` (text, default empty: a label for the user), `createdAt` (time), `elements` (an object): all REQUIRED except `notes` and `state`. One value of `state` is reserved: `Finished (locked)`, compared without regard to case or to white space at either end, marks a locked version. The reference implementation refuses to save over or delete a locked version, and to change the size of the project while one is locked, until the user unlocks it, which empties `state`. A program that does not know the value shows it as any other label and SHOULD keep it.

An importer MAY set `displayRoot` (boolean, default false) for a top-level entry in the source tree.
A reader shows this entry at the top level and keeps its children beneath it. `parentId` in the version index
still identifies the storage parent. The index retains a single storage root for reconstructing the images.
For imported versions `createdAt` can record the original creation time. Optional `sourceChangedAt` (time)
records the source modification time in UTC. Later edits to local metadata leave those timestamps unchanged.

A child created by combining saved versions MAY carry a `versionMerge` record. The common base is its parent.
The record gives the operation (`union`, `subtract` or `intersection`), `base`, `a` and `b` with each version's ID,
name and per-element SHA-256 hashes, plus `elementIds` and `changedBytes`. Each entry in
`choicesByElementStartEndExclusive` gives an index in `elementIds`, start byte, exclusive end byte and the choice
`A`, `B` or `Base`. The stored child image remains authoritative if a source is later removed.

A version MAY carry `builtFromParts` (an object): its image is built from other versions of the project and can be
built again from them on request. `base` and each entry of `parts` (2 to 16 entries, in the order they are put
together) give a version's `versionId`, its `name` and its per-element SHA-256 hashes (`sha256`) as they were at the
last build; `base` and `parts` are REQUIRED. The image is the union of the changes each part makes to the base, as
`versionMerge` describes for `union`: the first two parts are combined against the base, then each further part
against the result so far. `result` gives the per-element SHA-256 of the image the last build stored and `builtAt`
its time. Each entry of `choices` records a decision that was not the automatic one: `part` (the index in `parts` of
the part being added, 1 or more), `elementId`, `start` and exclusive `end` byte, `take` (`A` for the parts before,
`B` for this part, or `Base`), `seen` (the SHA-256 of the range's bytes in the base, in the result so far and in the
part, one after another) and, where the decision covers only some bits, `mask` (two hexadecimal digits per byte of
the range). A builder uses a recorded choice again only where `seen` still matches, and asks otherwise.
[examples/built-from-parts.versions.json](examples/built-from-parts.versions.json) is a version index with one such version.

* The stored image remains authoritative. A reader shows and exports it whether or not the base and parts still
  exist or have changed, and MUST NOT build it again unasked.
* A writer that understands the key does not edit such a version by hand: it refuses edits to a working copy based
  on it, replaces the image only by a build (as it replaces any saved version, with the key updated in the same
  index write) and removes the key when the user makes the version an ordinary one.
* A base or part whose hashes differ from the recorded ones, or that no longer exists, means the version is out of
  date. A `result` that differs from the version's own hashes means that a program that does not know the key
  changed the image.
* A writer that does not understand the key keeps it (section 16.6) and otherwise treats the version as any other.

A version MAY also have `importPath` (text), the path of the source file selected for that import, before any conversion. This is descriptive metadata.
A reader MUST NOT use the path to retrieve or rebuild the version. For the first import alone, a missing path can be displayed from
`project.json` under `properties.importSource`. Moving the original marker does not move the source path. New saves and duplicates do not inherit it.

* Exactly **one** version has `parentId` `null`: the **first import**. Its bytes are `elements/<elementId>.bin`.
* `versionId`s are unique safe identifiers. Every `parentId` names another version, and **every version leads back to the first import through its parents**: versions that name only each other form a loop and a reader MUST refuse the project (a reader MUST still guard against loops when it rebuilds, section 10). A project has at most 100,000 versions.
* `elements` has **one entry for every element** of `project.json`, named by `elementId`; each entry is `{ "length": u64, "sha256": SHA-256 }`, the length (MUST equal the element's `length`) and the SHA-256 of
  the bytes the version has for that element. For the first import `sha256` MUST equal the element's `sha256`.
  Each entry MAY include `fileLayout` for a text image. It records the first data address, occupied address blocks,
  fill byte, record size, line ending and format metadata (including any execution start). Blocks MUST be non-empty,
  sorted, separated and inside the 32-bit address space. The first starts at `baseAddress` and the span through
  the last block MUST equal `length`. Hashes cover the complete flat image including gap bytes. A writer MUST
  preserve the layout when saving or duplicating a version. Binary imports omit the field.
* A version never changes after it is written. Saving a version adds a version whose parent is the working base and makes it the working base.

A reader refuses a project whose `versions.json` breaks these rules.

## 9. The first import and version files (`.ltv`)

The bytes of each element in the first import are `elements/<elementId>.bin`, exactly `length` bytes, whose SHA-256 is the element's `sha256`. A reader MUST check both (length and hash) before using it.

Every other version stores one file per element, `versions/<versionId>/<elementId>.ltv`, with this binary layout:

| Offset | Bytes | What |
|---|---|---|
| 0 | 8 | The ASCII text `LTVBLOB1` |
| 8 | 4 | `H`: the length of the JSON header, **unsigned little-endian**; at most 65536 |
| 12 | `H` | The JSON header (below), UTF-8 |
| 12 + `H` | the rest | The body |

The header is a JSON object ([schema](schema/ltv-header-1.schema.json)):

```json
{"schemaVersion":1,"writtenBy":{"app":"LlandowEditor","version":"0.0.1"},
 "versionId":"stage1","elementId":"flash","kind":"delta",
 "baseVersionId":"original","length":1024,"sha256":"ee93...b881","ranges":2}
```

| Key | Type | Meaning |
|---|---|---|
| `schemaVersion` | whole number | REQUIRED, 1. |
| `writtenBy` | `{ "app", "version" }` | REQUIRED. Information only. |
| `versionId` | safe identifier | REQUIRED. MUST equal the name of the folder the file is in. |
| `elementId` | safe identifier | REQUIRED. MUST equal the file name without `.ltv`. |
| `kind` | `full` or `delta` | REQUIRED. |
| `baseVersionId` | text | REQUIRED for `delta`; absent for `full`. The version the changes are against. |
| `length` | u64 | REQUIRED. The length of the bytes the file rebuilds to. MUST equal the length `versions.json` records for this version and element. |
| `sha256` | SHA-256 | REQUIRED. Of the bytes the file rebuilds to. MUST equal the one `versions.json` records. |
| `ranges` | whole number | Default 0. For `delta`: the number of records in the body. For `full` it is 0. |

**Full** (a checkpoint): the body is the element's bytes, exactly `length` of them, nothing more.

**Delta**: the body is `ranges` records, one after another, with **nothing after the last**. Each record:

| Bytes | What |
|---|---|
| 8 | The offset of the range in the element, unsigned little-endian |
| 4 | The length `N` of the range, unsigned little-endian, **at least 1** |
| `N` | The bytes there in the base version (checked when rebuilding) |
| `N` | The bytes there in this version |

Ranges are **sorted by offset, do not overlap, and lie inside the element**. A writer SHOULD store changed runs that have 6 or fewer unchanged bytes between them as one range (the reference writer does; readers MUST accept any
sorted, non-overlapping set that rebuilds correctly). The delta is against the version named by `baseVersionId` in the file itself, so it rebuilds the same bytes whatever the tree says; the base SHOULD be the version's parent.
A writer writes a **full** copy instead of a delta when the chain of deltas down to the nearest full copy would pass 16 hops, or when the delta would cover more than a quarter of the element.

Worked example: [examples/Example.ltproj/versions/stage1/flash.ltv](examples/Example.ltproj/versions/stage1/flash.ltv) is 299 bytes: `4c 54 56 42 4c 4f 42 31` (`LTVBLOB1`), `01 01 00 00` (`H` = 257), the 257 bytes of
JSON header shown above in full form, and a body of 30 bytes holding two records:

```text
20 01 00 00 00 00 00 00   offset 0x120
02 00 00 00               length 2
e8 03                     before
4c 04                     after
60 02 00 00 00 00 00 00   offset 0x260
01 00 00 00               length 1
a5                        before
b5                        after
```

## 10. Rebuilding a version

To rebuild version `V` of element `E`:

1. Let the chain be `V`. If `V` is the first import, its bytes are `elements/<E>.bin`: read it and check its length and SHA-256 against `project.json` and `versions.json`.
2. Otherwise open `versions/<V>/<E>.ltv`; check the magic, the header (`versionId`, `elementId` equal the names; `length` and `sha256` equal the ones in `versions.json`; format number).
   If it is `full`, the bytes are its body; check the length and the SHA-256.
3. If it is `delta`, rebuild `baseVersionId` (the same procedure, recursively or in a loop), copy it, and for each record check that the element has the before-bytes at the offset, then write the after-bytes.
4. Compute the SHA-256 of the result and compare it with `versions.json`. **Any mismatch is an error and the result MUST NOT be used.** A reader MUST NOT "repair" a mismatch.
5. A chain longer than the number of versions is a loop and an error. A reader MUST also stop at a fixed number of hops (the reference implementation stops at 1024; a conforming writer never passes 16) and MUST NOT hold more than one rebuilt copy plus the file being read in memory
   while it follows the chain. Every length it reads from a `.ltv` (the header length, `length`, `ranges`, a record's length) MUST be checked against the size of the file or against `length` **before** it allocates or copies by that number, and `length` MUST NOT exceed 64 MiB.
   A `delta` header names its base by `versionId`, which MUST be a safe identifier and a version of the project.

A reader MAY keep rebuilt bytes in `.lteditor/versions/<versionId>/<elementId>.bin` and use them only when their length and SHA-256 are the recorded ones.

## 11. The journal

Each journal holds the edits made since its base version was saved. The **working copy** is that base with these edits applied.
These rules apply independently to every draft in section 8. Each journal is text, **one entry per line**, each line

```text
<json> SP <check> LF
```

where `<json>` is a JSON object written on one line, `SP` is one space (0x20), `<check>` is the **first 16 lowercase hexadecimal digits of the SHA-256 of the exact bytes of `<json>`** (the
bytes before the space), and `LF` is the byte 0x0A (not CRLF). A reader finds the check by splitting at the **last** space of the line (JSON text may contain spaces). A check in capital letters does not match.

The first line is the **header**, the others are **records**.

```text
{"schemaVersion":1,"baseVersionId":"stage1"} dc803b08dab092ff
{"seq":1,"elementId":"flash","offset":290,"before":"f203","after":"5604"} f618b3ad1eac1f16
```

Header: `schemaVersion` (whole number, REQUIRED) and `baseVersionId` (REQUIRED, the version the edits sit on). Record: `seq` (u64), `elementId`, `offset` (u64), `before` and `after`
(hexadecimal digits, even number of digits, either case when reading, lower case when writing, no spaces; **the same length**), all REQUIRED. Bytes are replaced, never inserted or removed.

Worked check value: the first 16 digits of `SHA-256("{"schemaVersion":1,"baseVersionId":"stage1"}")`, that is of the 44 bytes before the space, are `dc803b08dab092ff`.
The second line's JSON is 73 bytes and its check `f618b3ad1eac1f16`. ([../tools/make_minimal_project.py](../tools/make_minimal_project.py) computes them.)

Reading, in order:

1. A missing `working/journal` means no unsaved edits when `workingDrafts` is empty. Missing or empty files named by `workingDrafts` are invalid. A file that has no valid header line is invalid and the draft does not open. **A file of 0 bytes** is not a journal the editor ever writes (it is written whole and moved into place), so it can mean the file was cut
   to nothing and unsaved edits were lost with it: a reader MUST NOT treat it as an ordinary missing journal in silence. The reference implementation opens the project, writes a new journal and tells the user that unsaved edits may have been lost (a reader MAY refuse the project instead).
   The header's `schemaVersion` follows section 5 (a newer one: the project does not open). The header's `baseVersionId` MUST be a safe identifier.
   The file is at most 256 MiB and a line at most 268,439,552 bytes (four times the largest element, for its hexadecimal `before` and `after`, plus 4096): a larger file is refused unread. A line ends with LF alone: a line that ends with CR LF is **not** good (the reader's message says so),
   and neither is one whose check digits are capitals.
2. Lines are split at LF. A last line without a LF is incomplete. A line is **good** when it has a space, its check matches the bytes before the last space, and the JSON is the right kind of object (header or record).
3. If the header's `baseVersionId` differs from its indexed base (`workingBaseVersionId`, or the draft's `versionId` when `workingDrafts` names the journal), the journal belongs to another version. A reader MUST refuse the draft, except that it MAY accept a journal that
   holds no records, or whose records produce exactly the bytes the working base already has: that is what is left when saving a version was interrupted after `versions.json` was written.
4. A line is also bad when its record is not of the right shape: `elementId` is not a safe identifier; `seq` is 0; `before` and `after` are not of the same even number of hexadecimal digits, or are not hexadecimal. **The `seq` numbers rise by exactly one**: the first record's number is
   1 or more (a writer carries the numbers on when a version is saved, so the first record of a journal is not always 1), and each next record has the number of the one before plus one; a record that repeats a number, skips one or goes back is a bad line like any other. A `seq` that cannot be incremented is invalid.
5. Records are applied in file order. For each: the `elementId` MUST name an element, the range MUST lie inside the element **(checked from the offset and the length of `before`, without overflow, before the hexadecimal is decoded or anything is allocated)**, and the bytes there MUST equal `before`; otherwise the project is invalid.
6. A bad line that is the **last** line (not good, or without LF) is an append that never finished: it was never acknowledged, so it is dropped, and a writer cuts the file back to the last good line. The reference implementation tells the user that it dropped it.
7. A bad line **with a good-looking line after it** is damage, not a crash. A reader applies the good lines before it, opens the project **read-only**, and leaves the file exactly as found. A `seq` gap, repeat or step back is judged like any other bad line: at the end it is torn, in the middle it is damage.

A writer appends one line for each edit and writes it to disk before acknowledging the edit. It MUST NOT rewrite earlier lines. A journal is never trimmed except by saving a version (a new journal is then written for the new working base).
A reader MUST NOT delete a journal. A writer retiring a clean draft MUST remove its index entry atomically
before removing the file. A draft with unsaved changes must remain recoverable unless the user discards it.

## 12. Packs

`packs/packs.json`: `{ "schemaVersion": 1, "packs": [ { "packId": safe identifier, "enabled": boolean } ] }`: the packs in order, with whether each is switched on. Each pack is the file `packs/<packId>.json`. A reader refuses a project
whose `packs.json` names a pack that is missing, whose file holds another `packId`, or that has an unsafe `packId`. A writer writes the pack file before `packs.json` names it, and removes a pack from `packs.json` before deleting its file.

A pack file is the **map model** of the `.ltdef` format ([../ltdef/LTDEF.md](../ltdef/LTDEF.md), sections 6 to 14) plus the project's own keys ([schema](schema/pack-4.schema.json)).

A pack file is always written as schema **4**, whatever its maps use. Readers MUST also accept 1, 2 and 3, which are schema 4 without some of what a map can hold: schema 3 has no cumulative axes (the LTDef feature `cumulativeAxes`), schema 2 also has no `axisLayout` or `sourceMetadata`, and schema 1 also has no `rowsReversed` that is true.
Readers MUST refuse any other number, and a number too low for any map, potential map or dismissed map of the pack, including in disabled packs.
The number applies to that pack file alone. `packs/packs.json` and `project.json` retain schema 1.
The optional map field `initialShow` retains the preferred cell display from LTDef. A reader can ignore this preference.
The [example pack](examples/reversed-rows.pack.json) contains the same table as the [definition example](../ltdef/examples/reversed-rows.ltdef)
on element `main`.

| Key | Type | Meaning |
|---|---|---|
| `schemaVersion` | whole number | REQUIRED. Written as 4; 1 to 3 are read, as above. |
| `packId` | safe identifier | REQUIRED. |
| `name` | text | REQUIRED. |
| `origin` | `user`, `imported`, `library`, `scan` or `family` | REQUIRED. Where the pack came from. |
| `createdAt` | time | REQUIRED. |
| `language`, `folders`, `maps`, `valueTables`, `symbols`, `faultTables`, `patches`, `description`, `author`, `licence`, `revision`, `modifiedAt`, `source`, `memory` | | Optional; as in `.ltdef` (`definition.*` there, top level here). `source` may also hold `converter`, a provider record (see `receipts.json`): the plugin or extension that converted the imported file into the definition. The editor writes it into the project's pack only; a definition file read from outside never sets it. |
| `owner` | text or `null` | Source key for whole-pack sync. Detectors use `<provider>:<pack key>` and explicit file imports use `@file:<digest>` scoped to the file location and original memory. Personal packs have no owner. The key is local to the project and is omitted on export. |
| `dismissed` | list of `{ "map": map, "dismissedAt": time }` | Hidden source maps and dismissed potential maps. Stored per pack across refreshes and omitted on export. |

Differences from a `.ltdef`:

* Every **map** and every **patch** has an `elementId` (REQUIRED): the element it is on. `file` symbols and fault tables may carry an `elementId` (a `file` symbol or fault table MUST name an element of the project and lie wholly inside it); `ram` symbols have none.
* A map may have `potential` (boolean, default false): found by a detector and not yet confirmed. Such maps are not exported.
* Nothing is optional that a `.ltdef` leaves out and that the pack's own keys make required: the file has no `target` (the elements are in `project.json`) and no `formatVersion`/`requires`: the pack schema version covers it.
* **A pack that is not valid refuses the project.** In a `.ltdef` an invalid map is left out; in a project every map MUST be valid (LTDEF section 9.8) for its element's length, every identifier and reference MUST be correct, every value table, symbol and fault table MUST be valid, and
  `inputs` and `valueTable` MUST name items of the same pack. Map identifiers are unique within a pack; patch, value table, symbol and fault table identifiers likewise.
* The linear fit beside a formula is made again by the reader; a reader does not trust it.
* Value table identifiers belong to their pack and are not shared with others.

## 13. The other files

Each carries `schemaVersion` and is optional unless said. All unknown keys are ignored. The schemas in [schema/](schema) give the types.

* **`comments.json`** (ESSENTIAL): `{ "schemaVersion": 1, "comments": [ ... ] }`, `comments` default empty. Each entry is a note or marker:
  `noteId` (safe identifier), `elementId`, `space` (`file`; default `file`), `offset` (u64), `length` (u64, at least 1; default 1), `text` (default empty), `kind` (`note` or `marker`; default `note`), `createdAt`, `modifiedAt` (text; default empty).
  A reader MUST keep entries it cannot read as they are.
  An entry MAY carry `bookmark` (boolean). When it is `true` the entry is a bookmark, not a note to read: a place to come back to, with `text` as its label, which may be empty. The reference implementation writes one with `kind` `note` and `length` 1, lists it with the bookmarks and leaves it out of the notes. A program that does not know the key shows the entry as a note; one that rewrites the file SHOULD keep the key, or the bookmark becomes a note. These bookmarks are apart from the numbered ones of `bookmarks.json`.
* **`bookmarks.json`**: `{ "schemaVersion": 1, "bookmarks": [ { "slot": 0..9, "elementId", "space": "file", "offset" } ] }`, sorted by slot. On opening, a bookmark that does not point into its element (unknown element, `space` other than `file`, bad slot, `offset` not below the element's length) is dropped.
* **`mirror-ranges.json`** holds directed review rules. The source and target each store a stable element ID and a local byte offset. The length applies to both. Automatic checks compare the working pair, substituting the proposed bytes for the active memory during export. Rules never cause an automatic write. The file limit is 1 MiB and a pair can cover up to 16 MiB.
* **`map-states.json`** records named patterns for a set of maps sorted by pack and map IDs. Each member includes the SHA-256 of the definition (a tuple of the map and shared table when the map uses a shared table) and raw values in displayed row order. A null leaves a field alone. Labels and patterns must be unambiguous within a selection. Custom denotes no matching pattern. The file limit is 2 MiB with up to 512 patterns and 4,096 cells per pattern.
* **[`map-sequences.json`](schema/map-sequences-1.schema.json)** stores up to 128 named sequences with 1 to 64 ordered steps, limited to 2 MiB in total. The unnamed start pattern records all raw fields and definitions for up to 4,096 selected cells. Each numeric step uses a zero-based member index in that pattern and a shown value or percentage. A range check uses inclusive minimum and maximum values. A state step must match a current named state for a subset of those members. Simulate the entire sequence and require fresh approval before writing any changes.
* **[`bank-groups.json`](schema/bank-groups-2.schema.json)** stores optional, operator-approved bank membership: `{ "schemaVersion": 2, "groups": [ { "name", "source", "targets", "keepInStep" } ] }` ([example](examples/bank-groups.json)). Each member is an ordered pair of pack ID and map ID.
  Each named group has one source and a list of targets. Membership grants no permission to edit a map. Recheck the active element,
  current layout and target values before proposing any changes. Missing or disabled definitions require review.
  `keepInStep` (boolean; default false) asks that the members stay identical: while it is true, a program MAY propose an edit of one member's cells for every other member as well. It MUST first show every map that would change and how many cells in each,
  write all of them as one undoable step, and write nothing at all when one member cannot take the edit. It never changes a group on its own account: a member that differs for any other reason is only reported. At most one group with `keepInStep` holds a given map.
  Number 1 is the same without `keepInStep`; a reader MUST refuse 1 with that key. A file with unknown keys is refused, not read in part.
* **[`map-flags.json`](schema/map-flags-1.schema.json)**: `{ "schemaVersion": 1, "flags": [ { "packId", "mapId", "flag" } ] }`, `flags` default empty. One entry for each map the user flagged while working through the maps: `flag` is `toCheck` (still to look at) or `done`. A map without an entry has no flag. Entries are sorted by `packId`, then `mapId`, and a pair appears once; a reader that finds a pair twice uses the last. A missing file means no map is flagged, as in every project written before this file existed. The flags say nothing about the bytes and change nothing a version stores. A reader MUST keep an entry whose `flag` it does not know, or whose pack or map is not in the project (the map may come back), and shows no flag for it.
* **[`map-joins.json`](schema/map-joins-1.schema.json)**: `{ "schemaVersion": 1, "joins": [ { "name", "kind", "members", "value" } ] }` ([example](examples/map-joins.json)). A join is a named, ordered list of maps that a program shows and edits together as one table, for a table that is stored in separate blocks. It is a view: the members stay separate maps in their packs, nothing about a join is written into a pack, and the file changes nothing a version stores. A missing file means no joins, as in every project written before this file existed.
  `members` are the parts in join order, each an ordered pair of pack ID and map ID: 2 to 256 of them, no pair twice. `kind` says how they are put together. `rows`: the parts below each other, each adding its rows. `columns`: the parts side by side, each adding its columns. `bytes`: exactly two 8-bit parts of one size, the first holding the high byte and the second the low byte of one 16-bit number in each cell.
  `value` is present exactly when `kind` is `bytes`, because neither 8-bit part can say how the 16-bit number is read: `{ "signed", "factor", "offset", "unit", "precision" }`, with shown value = number × `factor` + `offset`, `factor` not 0, `unit` of at most 32 characters and `precision` 0 to 8 digits after the point (absent or null: automatic). For `rows` and `columns` the joined table is read as its parts are.
  A name has 1 to 100 characters, not only spaces, and names differ without regard to case. There are at most 256 joins, and the file limit is 1 MiB. A file with unknown keys, or one that breaks a rule of this paragraph, is refused whole, not read in part, and is not written over.
  The file records no layout. Each time a join is used, a program MUST look its members up in the enabled packs and check that they still fit together: all in the active element, none a potential map, no byte in two parts, equal length across the join, equal breakpoints and units across it, and for `rows` and `columns` the same storage, conversion and unit. A join that does not pass is shown as needing review and nothing is written through it; a program MUST keep its record (the map may come back). A write through a join changes only bytes of its members' cells, each cell as its part stores it, and all of them as one undoable step.
* **`view.json`**: how the user last looked at the files. Every key optional (defaults in the schema); a file that cannot be read is ignored.
* **`identity.json`**: `{ schemaVersion, obtainedAt, source, elementId, result }`. `result` is an identification service's answer exactly as given (any JSON); a reader uses what it knows of it. `source` says who gave it: the online service, or, for a plugin or extension, the text `local identification by` and the provider; that answer is `{ "status": "matched", "identity": { ... }, "local": { "provider": <provider record>, "confidence": 0 to 1, "byteOrder": text or absent, "notes": [text] } }`.
* **[`diagnostics.json`](schema/diagnostics-1.schema.json)** holds completed read-only diagnostic reports in `entries`. Each `elementId` and lowercase `sha256` pair MUST be unique. The optional `providerId` records the registered detector for grouping saved reports. A missing ID leaves the report unattributed. A reader MUST match both and the byte `length` against the active working image before displaying a report. Offsets are zero-based within that element. A code's address and positive byte length appear together and MUST fit inside the image. A mask requires two bytes. A table location has an exclusive end. A ready result may have empty `maps` and `dtcs` arrays. Unavailable or incomplete results MUST NOT overwrite a saved report. Keeping a report does not authorise any service operation.
* **`version-identity.json`**: `{ schemaVersion, versions: { <versionId>: { obtainedAt, source, elementId, result, differentEcu } } }`. `versions` MUST be an object. `differentEcu` is a sentence when the answer disagrees with the project's own ECU, else `null`.
* **`checksums.json`**: `{ schemaVersion, blocks: [ ... ], originalEvidence }`. A block: `id`, `name`, `elementId` (default empty: the first element), `algorithm`, `ranges` (`[ { "start", "end" } ]`, start inclusive and end exclusive), `storage`
  (`{ "offset", "order": "big" or "little" (default big), "withComplement": boolean }`), `needsOriginal`. An `algorithm` has a `kind`: `sum` (`word` 1, 2 or 4 bytes; `bits` 8, 16 or 32; `complement` `none`, `ones` or `twos`; `order`), `crc` (`width` 8 to 32, `poly`, `init`, `refin`, `refout`, `xorout`)
  or `routine` (`id`, `params`: a named routine of the reading program; the parameters are passed to it unread). `originalEvidence`: `{ sha256, source: "userMarked" | "readFromEcu" | "serverVerified", note, recordedAt }`: why the original is believed to be stock.
  The primary element uses `originalEvidence`. Optional `elementEvidence` maps each additional element ID to its own evidence record.
  A declaration applies only to that memory and the matching Original hash. `readFromEcu` records the operator's declaration.
  Marking a version as Original does not establish stock status.
* **`receipts.json`**: `{ schemaVersion, receipts: [ ... ] }`: one record per export. A receipt: `receiptId`, `at`, `file`, `format`, `baseAddress`, `elementId`, `versionId`, `versionName`, `versionSha256`, `unsavedEdits` (the bytes exported held edits that were not saved as a version),
  `imageSha256`, `length`, `fileSha256` (of the file as written, when it could be read back), `checksums` (a summary for the emitted image), `confirmed`, `user`.
  `job` (REQUIRED) holds the export-time text fields `projectName`, `clientName`, `number` and `clientId`. An empty `clientId` means unlinked. Readers preserve these fields when the project or directory changes. A receipt without `job` is refused.
  Optional `checksumMethods` records each built-in or provider block checked against the emitted image and any applicable online result.
  Each entry includes `block`, `methodId` and `state`. The state records verification, correction and recheck, failure or the reason a check was unavailable.
  `methodVersion` and the `provider` record are present when known. Older receipts can omit this list.
* **`version-details.json`**: `{ schemaVersion, versions: { <versionId>: { outputPs, outputKw, torqueNm } }, comments: [ { commentId, versionId, at, author, text } ] }`: the output and torque typed for a version (text; empty values not stored), and comments on a version (or on the project when `versionId` is absent).
  Optional `folders` maps organisational names to arrays of unique version IDs. A version belongs to at most one folder. Empty folders are allowed. Readers ignore references to removed versions. Folder membership has no effect on parent IDs or merge bases.
* **`attachments/attachments.json`**: `{ schemaVersion, attachments: [ ... ] }`, always written as schema **2**. Schema 1 is the same list without recordings (`projectLog` below) and is read; a reader MUST refuse the list of any other number, and one of schema 1 that names a recording. An attachment: `attachmentId`, `versionId` (absent: the project), `fileName`, `source`, `addedAt`, `length` (at most 268435456), `sha256`, `kind`
  (`mapList`: a map list file whose maps were imported, kept as it was; `convertedFile`: a file that a plugin or extension turned into the binary of the version `versionId`, kept as it was; absent: a file the user linked), `packId` (for `mapList`: the pack the maps went into),
  `conversion` (for `convertedFile` only, added without a new format number: `{ provider, element, notes }`, with `provider` a provider record as in `receipts.json`, `element` the name of the binary of the file that the version holds and `notes` what the converter said; a reader that does not know it ignores it). The file is `attachments/<attachmentId>/<fileName>`. `attachmentId` MUST be a safe identifier
  and `fileName` MUST be one plain file name (section 4: no `/` or `\`, no `:`, no control character, none of `< > " | ? *`, not `.` and not starting with `..`, not ending with a dot or a space, not a device name, not empty, at most 255 bytes).
  `versionId` and `packId`, when present, MUST be safe identifiers, an `attachmentId` MUST NOT appear twice, and there are at most 100,000 attachments. **A reader MUST refuse the list when one entry breaks any of this**: the reference implementation refuses the **whole file** (nothing in it is listed, opened, exported or deleted,
  and a writer will not write it) and tells the user which entry and why; it does not drop the entry and keep the rest. A program MUST NOT open, copy or delete any path it builds from these keys without having checked them, MUST confirm that the path lies inside `attachments/` of the project and is a plain file (not a link, not a folder), and MUST NOT
  pass a path to the operating system's "open" unless it is such a path. **Opening a linked file with the system's program runs a program** when the file is one (an `.exe`, `.bat`, `.cmd`, `.lnk`, `.ps1`, `.js` and the like): the reference implementation opens only a file of a type on a short list of documents, pictures
  and data (`txt log csv tsv json md pdf png jpg jpeg gif bmp tif tiff webp xlsx xls ods docx doc odt rtf a2l kp xdf ltdef`, by the last extension) and for any other file shows it in its folder instead of opening it.
* **Native project logs.** An entry of `kind` `projectLog` is a recording. It requires `versionId`, a file name ending in `.ltlog`, a positive `length` and a `log` object. Its `sha256` covers the encoded recording.
  The `log` object requires a safe `elementId`, `binarySha256` for the rebuilt saved image of that memory and `info`. The summary `info` holds `originalName` (one plain file name), `format` (source format), `durationMs` (nonnegative milliseconds), `channels` (positive count) and optionally `startUtcMs` (Unix milliseconds). `packId` and `conversion` are omitted.
  Before analysing a recording against the named binary, readers MUST check both hashes. A changed binary requires an explicit association review. Writers MUST preserve the tested digest when overwriting a version and MUST resolve linked logs before deleting it.
* **Project index.** A program that lists projects may keep a cache outside the projects; it is not part of a project and is not specified here.

## 14. Backups and resizing

A program that **changes the size** of an element first copies every file it will change into a backup folder, writes a record, makes the change, and marks the record done, so that an interrupted
change can be undone. A program that does not only needs to know what is in the folder and what to do when it finds a record.

`backups/resize-<UTC time>/` holds `backup.json` ([schema](schema/backup-1.schema.json)) and, under `files/`, copies of the files as they were before, at the same relative paths.

`backup.json`: `schemaVersion`; `writtenBy`; `kind` (REQUIRED, `resize`); `from`, `to` (the project format number, equal); `startedAt`; `state`; `steps` (list of text); `files` (a list; each entry has `file`, the relative path with `/` between the parts; `change`, which is `changed`, `created` or `removed`; `sha256`, of the file before the change, absent when it was created; `notes`, a list of text, default empty; `readOnly`, a boolean, default false, true when the file was read-only on disk; and `newSha256`, of the file as the resize wrote it); `resize` (an object, free-form:
`elementId`, `front`, `back`, `fill`, `oldLength`, `newLength`).

`state` is `applying` (backed up; the project files are being changed), `done`, `rolledBack` (interrupted, then put back), `restoring` and `restored` (put back on request).
A backup folder without `backup.json` never finished: the project was not touched. A `file` is a relative path whose parts are separated by `/`; **every part MUST be one plain file name** (section 4), and the path MUST NOT start with `/`, contain a drive letter, `..`, or a backslash. A reader checks every `file` of a record (and that the path lies inside the project) before it reads or puts back any of them.

* A record in state **applying** means the project may be half old and half new. A reader MUST NOT open the project for reading or writing (it may be inconsistent); the next **writer** checks every backed-up copy against its `sha256`,
  puts each file back (removing files the record lists as `created`), and sets `rolledBack`, which leaves the resize undone. If any copy is damaged it changes nothing and refuses the project.
* A record in any other state needs nothing.
* A program MUST NOT delete a backup folder.
* A **resize** adds to or cuts from the start or the end of one element, in every version at once, with a fill value for new bytes. It changes every version of the element (the first import, every `.ltv`, `versions.json`, `project.json`, `summary.json`), moves or removes
  regions, maps, symbols, fault tables, notes, bookmarks and checksum blocks with their bytes, and refuses to run while there are unsaved edits. A program that does not implement it MUST NOT change the length of an element by any other means.

A program that restores a resize does so only while every file the resize wrote still has its `newSha256`, so that nothing saved since is lost.

## 15. Opening a project

A reader opens a project in this order (a reader may do less; it MUST NOT do the steps in a way that reads data it has not checked):

1. `project.json` MUST exist, else the folder is not a project (or, when `elements`, `versions` or `working` exist, was never finished). Finish or refuse an unfinished backup record first (section 14).
2. Read and check `project.json` (section 6), then `versions/versions.json` (section 8) against it, then `packs/packs.json` and every pack (section 12) against the manifest, then `comments.json`, then `bookmarks.json` and `view.json` if present.
   Each file's format number: section 5.
3. Load the bytes of every element: `elements/<id>.bin`, length and SHA-256 checked, is the first import. The working base version is rebuilt (section 10) and the journal replayed onto it (section 11).
4. `summary.json` is read or derived.
5. As a writer: take the writer lock (section 16.2), remove leftover temporary files and version folders that `versions.json` does not name, and bring a missing or stale summary up to date. Without the lock, or on any
   problem that stops writing, the project is **read-only**.

A reader MUST refuse a project that fails a check; it MUST NOT correct, rewrite or delete anything while reading.

## 16. Writing a project

### 16.1 Atomic writes

Every JSON file and every binary file is written to a temporary file in the same folder, named `.<name>.tmp-<id>` (a dot, the name, `.tmp-`, a unique text), flushed to disk, and then **renamed** over the old one. A crash leaves the old file or the new one, never a mix. A writer deletes leftover temporary
files (those whose name starts with a dot and contains `.tmp-`) when it opens a project. The journal is the exception: it is appended to (section 11).

### 16.2 One writer

A writer takes an operating-system exclusive lock on the file `.lteditor/lock` (creating the folder and file if needed, without truncating) and writes `process <pid> since <time>` into it for information. Another instance that finds the lock held opens the project **read-only**. The
operating system releases the lock when the process ends, however it ends, so a crash leaves no stale lock; the text in the file does not decide who writes. A program that cannot lock (a read-only medium) opens read-only.

### 16.3 Order of writes

* **Creating** a project: the first import (`elements/`), the versions (`versions/versions.json`), `packs/packs.json`, `comments.json`, the journal and `summary.json` first, and **`project.json` last**.
* **Saving a version**: the `.ltv` files first, `versions.json` last (then a new journal for the new working base).
* **Adding a pack**: the pack file first, then `packs.json`.

### 16.4 Checking for outside changes

Before rewriting `project.json` or `summary.json` a writer checks that each still holds what it last read or wrote (compare a SHA-256 of the content). If something else changed either, it writes nothing and tells the user. It checks the journal's length before every append, and if something else changed it, it stops and the project becomes read-only.

### 16.5 `createdBy` and `writtenBy`

A third-party writer sets `createdBy` to its own name and version when it creates a project and `writtenBy` to its own name and version every time it saves `project.json`. These are information; a reader MUST NOT behave differently for a project made by another program. Programs
SHOULD NOT claim another program's name.

### 16.6 What a writer keeps

A writer MUST NOT remove or change a key or file it does not understand, except where it changes what that data describes (for example, a resize moves addresses). In particular a writer that does not implement `checksums.json` still keeps it.

## 17. Writing a project from scratch: a recipe

This recipe builds the smallest valid project from one binary file. [../tools/make_minimal_project.py](../tools/make_minimal_project.py) follows it step by step using only the Python standard library, and
[examples/minimal-by-script.ltproj](examples/minimal-by-script.ltproj) is its output for [../tools/sample.bin](../tools/sample.bin) (a 128-byte file) with one edit saved as a version and one unsaved edit in the journal. The reference implementation reads it
without complaint (a test opens it and checks the bytes).

1. Read the binary: `image`, `L = length(image)`, `1 <= L <= 67108864`. `H0 = SHA-256(image)`.
2. Choose identifiers: `elementId` (`main`) and `versionId` (`original`), and a `projectId`.
3. Write `elements/main.bin` = `image` (no change at all).
4. Write `versions/versions.json` with `schemaVersion` 2: `originalVersionId` and `workingBaseVersionId` `original`; one version, `parentId` `null`, with `elements.main` = `{ "length": L, "sha256": H0 }`.
5. Write `packs/packs.json` (`{ "schemaVersion": 1, "packs": [] }`) and `comments.json` (`{ "schemaVersion": 1, "comments": [] }`).
6. For a second version with `image2` (the same length): `H2 = SHA-256(image2)`; find the changed runs; write `versions/<id2>/main.ltv` as a delta (section 9) with `baseVersionId` `original` (or a full copy: the body is `image2` and `kind` `full`); add the version (parent
   `original`, `elements.main` = `{ L, H2 }`) to `versions.json` and set `workingBaseVersionId` to it.
7. For unsaved edits: write `working/journal`: the header line for the working base, then one record line for each edit, each line `<json> <first 16 hex digits of SHA-256(json)>` and LF.
8. Write `project.json` **last**: `createdBy` and `writtenBy` your program, one element with `length` `L`, `sha256` `H0` and one region `{ "regionId": "all", "kind": "Flash", "start": 0, "length": L, "backing": { "type": "image", "offset": 0 } }`.
9. Optionally write `summary.json` (a reader derives it when it is missing).

A project written this way MUST pass [../tools/validate.py](../tools/validate.py) (which checks every JSON file with the schemas, every `.ltv` header and every journal check value) and open in a conforming reader.

## 18. Selection files (`.ltsel`)

A saved byte selection, independent of how a grid is laid out when it is loaded. It lives outside any project and has its own format number, which is 1 ([schema](schema/selection-1.schema.json)):

```json
{ "schemaVersion": 1, "elementId": "flash", "cellWidth": 2, "ranges": [[288, 352], [608, 609]] }
```

`schemaVersion` (REQUIRED) is read only when exactly 1; anything else is refused. `elementId` (text, optional) and `cellWidth` (whole number, REQUIRED) are information. `ranges` (REQUIRED) are `[start, end)` byte offsets. Loading on a file of `L` bytes
refuses a file with a range that is empty (`start` not below `end`) or that ends after `L`, and joins ranges that touch or overlap.

## 19. Conformance

A **conforming reader** implements sections 3 to 5, 15 and what it reads of 6 to 13, refuses what they say to refuse, and never changes a project it opens read-only. A **conforming writer** produces projects that satisfy sections 3 to 14 and 16, and checks that
what it wrote can be read back (hashes, journal checks). A program that writes only part of the files (no packs, no notes) is conforming if what it writes is valid and what it leaves out is valid empty (`packs.json` with an empty list, `comments.json`
with an empty list).

[examples/Example.ltproj](examples/Example.ltproj) is a complete project using most of the format, and [examples/minimal-by-script.ltproj](examples/minimal-by-script.ltproj) is the smallest. The schemas in [schema/](schema) check the shape of every JSON file; the rest (hashes, journal checks, `.ltv`
layout, cross-file rules) is checked by [../tools/validate.py](../tools/validate.py) in part and otherwise by a reader.

## 20. Security considerations

* A project, like any folder received from another person, is **untrusted input**. A reader MUST check every identifier that becomes a path (`elementId`, `regionId`, `versionId`, `packId`, `attachmentId`, `fileName`, and every `file` of a backup record) before building a path from it, and MUST NOT follow
  a link out of the folder. Safe identifiers contain no separator, no dot and no colon, and are not device names (section 4). The folders of section 3 (`elements`, `versions`, `working`, `packs`, `attachments`, `backups`, `.lteditor`) MUST be real folders in the project, and a file a reader reads MUST be a plain file inside it:
  a reader MUST NOT read, write or delete through a link (a symbolic link or a junction) that leads out of the project. The reference implementation refuses a project whose essential folders or files are links, and checks every path it builds is inside the project (resolving links) before it uses it.
* Lengths and offsets in files (`.ltv` ranges, journal offsets, map addresses) MUST be checked against the element's length without arithmetic overflow before any byte is read or written. A `.ltv` header length above 65536, a `length` above 64 MiB, a body that is not exactly the size the header
  describes, and a range that does not fit MUST be refused without allocating by the number given.
* Every file has a size limit, and a reader MUST refuse a file over it **before reading it** (from the size the file system reports, and again while reading, for a file that grows): see the limits below. No reader allocates by a count or a length in a file before checking it against the limits or the size of the file.
* A reader MUST NOT recurse on the structure of a file, except that it MAY use a JSON parser with a depth limit (the reference implementation's is 128 levels; it is never turned off). Folder paths in packs are flat text, and the version tree is walked with a loop and a visited set, not recursion.
* The **project index** (a cache a program that lists projects keeps outside the projects) holds absolute paths to projects on purpose: they are paths the user chose, not names from a project. The reference implementation drops from the cache any entry whose path *inside* a project is not a plain relative path.
* **Names that come from other places** become file names too: the name of a file the user drops or imports (`source.fileName` of a pack, the name of a linked file) is made safe the way section 13 says (never used as a path); the name of an exported file made from a pack or project name is made from letters, digits, spaces, `-` and `_` only,
  is never empty or a device name and is at most 100 characters (LTDEF section 19).
* Hashes protect against damage and accident, not against a person who can change the folder: that person can change a file and its hash together. A project is not a signature.
* Text in names, notes and descriptions is for display only (LTDEF section 19). Formulas in packs are arithmetic only.
* Checksums: the format records checksum **blocks** a user defined; it does not claim any file is valid for an ECU. A receipt says that checksums were not checked unless a program verified them.
* A program that copies a project SHOULD leave out `.lteditor/`, which holds a lock and a cache only.
* A third-party writer that deletes files it does not know, or rewrites a file it cannot read, can destroy data a newer program wrote: it MUST NOT (section 5).

### 20.1 Limits

The limits are generous. Nothing the reference writer produces is near one; a real project of a 64 MiB file with a few hundred versions is far below. A reader refuses what is above a limit and says which.

| What | Limit |
|---|---|
| One element (`length`) | 64 MiB (67,108,864 bytes) |
| Elements in a project | 64 |
| Regions of one element | 4,096 |
| Versions in a project | 100,000 |
| Packs in a project | 10,000 |
| Linked files (attachments) in a project | 100,000 |
| A linked file | 256 MiB (268,435,456 bytes) |
| A JSON file of a project (`project.json`, `versions.json`, `attachments.json`, `receipts.json` and the others) | 64 MiB |
| A pack file | 128 MiB (the `.ltdef` limit; the counts and text lengths of LTDEF section 17 apply to its maps, folders and patches) |
| The journal | 256 MiB (a writer refuses an edit that would pass it: save a version first) |
| The JSON header of a `.ltv` | 65,536 bytes |
| Delta records in a `.ltv` | no more than the element's length |
| Hops when rebuilding a version | 1,024 |
| A file name of a linked file | 255 bytes |
| An identifier | 64 characters |
| A saved selection (`.ltsel`) | 16 MiB |

## 21. Change log

| Format number | Date | Change |
|---|---|---|
| 1 (optional keys, same format) | 2026-12-31 | Description of what the reference implementation already writes; no schema changes. Section 8 names the reserved `state` value `Finished (locked)` of a locked version. Section 13 names the optional `bookmark` key of an entry of `comments.json`: a bookmark with a label. |
| 1 (optional metadata) | 2026-12-31 | Section 8 adds `builtFromParts` on a version: the base and parts its image is built from, with the choices of the last build. No schema number changes; a reader that does not know the key keeps it and treats the version as any other. |
| 1 (optional file) | 2026-12-31 | Section 13 adds the optional `map-joins.json`: named joins of maps that are shown and edited as one table (rows, columns, or the high and low bytes of one 16-bit number). The members stay separate maps; no pack and no version changes. A project without the file reads as before, and a reader that does not know the file ignores and keeps it (section 3). No schema number changes. |
| 1 (optional file) | 2026-12-31 | Section 13 adds the optional `map-flags.json`: a flag, `toCheck` or `done`, on any map. A project without the file reads as before, and a reader that does not know the file ignores and keeps it (section 3). No schema number changes. |
| 1, receipt `job` required | 2026-12-22 | A receipt always holds `job`, as every writer since the key was added has written it. |
| 1, attachment list written as schema 2 | 2026-12-22 | `attachments/attachments.json` is always written as schema 2, with recordings or without. Schema 1 is read. |
| 1, packs written as schema 4 | 2026-12-22 | Pack files are always written as schema 4, whatever their maps use. Schemas 1 to 3 are read. |
| 1, version index written as schema 2 | 2026-12-22 | `versions/versions.json` is always written as schema 2; `workingDrafts` may be absent or empty for a project with one working copy. Schema 1 is read. |
| 1 (optional keys) | 2026-12-22 | The entries of a pack's value tables gained the optional `colour` and `tooltip` of LTDEF 1.2. No schema number changes. |
| 1, pack schemas 3 and 4 | 2026-12-16 | Schema 3 covers axis layout and source metadata. Cumulative breakpoint storage requires schema 4. Project-local sequences are optional. |
| 1, version index schema 2 | 2026-12-15 | Section 8 adds a journal per editable version. The index advances to schema 2 on creating a second writable draft. Older editors refuse this index. |
| 1, pack schema 2 | 2026-12-14 | Reversed stored rows require schema 2 on the affected pack only. Older readers refuse the project when they encounter that pack. |
| 1 (optional metadata) | 2026-12-14 | Section 8 adds `importPath` for individual file imports. Its absence leaves the source unspecified except for the first import's existing project property. |
| 1 (limits and checks, same format) | 2026-12-12 | No change of the format or of what a writer produces. The rules a reader applies were made exact where this document left them open or the reference implementation was stricter or looser than the text: section 4 defines device names and plain file names; 8 requires every version to lead back to the first import and limits the number of versions;
10 limits hops and says what is checked before allocating; 11 requires the `seq` numbers to rise by one (a gap or repeat is a bad line), says what a 0-byte journal means, and lists the size limits; 13 refuses a whole attachments list on one unsafe entry and says what "open" may do; 14 checks every part of a backup path; 20 adds the limits table. **Files that were valid under the earlier text and are refused now:** a project with an identifier that is a Windows device name (`con`, `nul`, `com1` and so on) or a `regionId` that is not a safe identifier; a journal whose `seq` numbers are not one after another (the earlier text did not check them) or whose record has an `elementId` that is not safe, a `seq` of 0 or odd-length hex (read-only, or the last line dropped, as for any bad line); an `attachments.json` with an entry whose `fileName` has a control character, `:`, `<`, `>`, `"`, `|`, `?` or `*`, ends in a dot or space, starts with `..` or is a device name, or with a repeated `attachmentId` (the list is refused, the project opens); a project whose versions form a loop apart from the first import; more than 64 elements, 4,096 regions, 100,000 versions, 10,000 packs or 100,000 attachments; a file over its size limit. **A journal of 0 bytes**, which the earlier text said does not open, now opens with a message. A conforming writer's output is not affected. |
| 1 | 2026-12-12 | First published specification of the project format as the reference implementation writes and reads it. The format number 1 was in use before publication; it has not been raised. Pack files gained optional keys for definition metadata, formulas, value tables, symbols, fault tables, translations and patches without raising it (readers of 1 ignore keys they do not know). |

A change that a reader of an older number could misread raises the format number. Adding optional keys does not. See [../README.md](../README.md) for how to propose a change.
