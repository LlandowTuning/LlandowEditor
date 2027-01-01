# The `.ltpack` project pack format

Pack format number 1. Specification text licensed under CC BY 4.0 (see
[../LICENSE.md](../LICENSE.md)). The schema, example and tools beside this file are MIT
licensed. Anyone may write or read packs in this format without a licence or a fee.

## Contents

1. [Introduction](#1-introduction)
2. [Conventions and terms](#2-conventions-and-terms)
3. [The container](#3-the-container)
4. [The manifest (`ltpack.json`)](#4-the-manifest-ltpackjson)
5. [What a pack holds](#5-what-a-pack-holds)
6. [Leaving parts of a project out](#6-leaving-parts-of-a-project-out)
7. [Writing a pack](#7-writing-a-pack)
8. [Reading a pack](#8-reading-a-pack)
9. [Limits](#9-limits)
10. [Security and privacy considerations](#10-security-and-privacy-considerations)
11. [Conformance](#11-conformance)
12. [Change log](#12-change-log)

## 1. Introduction

A `.ltpack` file is **one project in one file**: a ZIP that holds a small manifest and then a
`.ltproj` project folder ([../ltproj/LTPROJ.md](../ltproj/LTPROJ.md)) exactly as it is on disk. It is what a tuner
sends to someone else, or keeps as a copy of a project at one moment. A project is not worked on inside a
pack: a reader copies the project out and works on the copy.

The format is designed so that:

* the files of the project are in the pack byte for byte, so unpacking it with any ZIP program gives a project folder that opens;
* a reader can tell, before it writes anything where projects are kept, that the pack is whole: the manifest gives the SHA-256 of every file;
* a pack from a newer program is refused with a clear reason, never half read;
* a pack can be written and read with a ZIP library, a JSON parser and a SHA-256 function.

The name `.ltpack.json` was once used for an export of map definitions. That format was replaced by `.ltdef` and
is not read; it has nothing to do with this one.

## 2. Conventions and terms

The key words MUST, MUST NOT, REQUIRED, SHALL, SHALL NOT, SHOULD, SHOULD NOT,
RECOMMENDED, MAY and OPTIONAL are to be interpreted as in RFC 2119 and RFC 8174 when, and
only when, they appear in capitals.

A **writer** is a program that makes a pack, a **reader** one that takes the project out of it. The **project
folder** is the one folder inside the pack that holds the project's files. A **plain file name**, a **whole
number**, **SHA-256** and a **UTC time** are as LTPROJ sections 2 and 4 define them. A **path** is one or more
plain file names joined by `/`.

## 3. The container

A pack is a ZIP file (PKWARE APPNOTE) whose name ends `.ltpack`. Only the parts of ZIP that every reader has are used:

* Each entry is compressed with **Deflate** (method 8) or not at all (**Store**, method 0). A writer MUST NOT use another method.
* **No ZIP64**, no encryption, no archive split over several files, and no entry that is a link. So a pack has fewer
  than 65,535 entries and every size and position in it is below 4 GiB; section 9 sets lower limits.
* Entry names are **UTF-8**, with `/` between the parts, and general purpose bit 11 is set. A name never starts with `/`,
  never holds `\`, `.` or `..` as a part, and every part is a plain file name.
* A writer MUST NOT write entries for folders. A folder exists because a file is in it; an empty folder is not carried.
* No two entries have names that differ only in upper and lower case.
* The times of the entries are information. The reference implementation gives every entry the time the pack was made, in UTC.

The entries are:

1. **`ltpack.json`**, the manifest (section 4). A writer MUST write it as the first entry, so that a program can
   recognise a pack and read what it is without looking at the rest. A reader finds it by its name.
2. **`<projectFolder>/<path>`**, one entry for every file the manifest lists and no other. `<projectFolder>` is the
   manifest's `projectFolder`; `<path>` is the file's `path`.

Nothing else is in a pack. A reader MUST refuse a pack that holds a file its manifest does not list.

## 4. The manifest (`ltpack.json`)

UTF-8 JSON, one object, no byte order mark. The reference implementation indents with two spaces and ends the file with a line feed.

```json
{
  "format": "ltpack",
  "formatVersion": 1,
  "writtenBy": {
    "app": "LlandowEditor",
    "version": "0.0.12"
  },
  "createdAt": "2026-12-31T18:04:11Z",
  "projectName": "Example",
  "projectFolder": "Example.ltproj",
  "leftOut": {
    "attachments": 0,
    "versions": 0
  },
  "files": [
    {
      "path": "bookmarks.json",
      "sha256": "…"
    }
  ]
}
```

| Key | Type | Meaning |
|---|---|---|
| `format` | text | Always `ltpack`. |
| `formatVersion` | whole number | The pack format number. This document describes **1**. |
| `writtenBy` | object | The program that made the pack: `app`, its name, and `version`, its version as it reports it. Information only: a reader never accepts or refuses a pack because of it. |
| `createdAt` | UTC time | When the pack was made. Information only. |
| `projectName` | text | The project's name, for a reader to show before it imports anything. Information only: `project.json` in the pack is what counts. |
| `projectFolder` | text | The name of the project folder: one plain file name that ends `.ltproj` (in any case) with at least one character before it. |
| `leftOut` | object | What the writer left out of the project (section 6): `attachments` and `versions`, each a whole number from 0 to 4294967295. Both are 0 for a whole project. |
| `files` | list | Every file of the project folder, each as `path` (relative to the project folder) and `sha256` (the SHA-256 of the file's bytes). The reference implementation writes them sorted by `path`, compared byte by byte; the order has no meaning. |

All keys are REQUIRED. The file's [JSON Schema](schema/ltpack-1.schema.json) says the same; a complete manifest is in
[examples/ltpack.json](examples/ltpack.json), which describes [the example project](../ltproj/examples/Example.ltproj).

**The manifest is strict.** Unlike the files of a project, an object of the manifest MUST NOT hold a key this document
does not give, and a reader MUST refuse a pack whose manifest holds one. A reader must never import a project while
not understanding part of what the pack says about it. A new key therefore needs a new format number.

**Reading the format number comes first.** A reader checks `format`, then `formatVersion`, before it looks at any other
key. A `formatVersion` larger than the reader knows means the pack was made by a newer program: the reader MUST refuse
the pack and say so, and MUST NOT judge the rest of the manifest, whose shape it may not know. A `formatVersion` that
is missing, 0 or not a whole number is invalid.

Rules the schema cannot express in full:

* Every `path` has at most 12 parts, and every part is a plain file name.
* No part of a `path` is `.lteditor` (in any case), and none is the name of a leftover temporary file: a name that starts with `.` and holds `.tmp-`.
* No two `path` values are the same when upper and lower case are not told apart.
* `project.json` is listed.
* There are at most 9,999 files, so that the pack has at most 10,000 entries.

## 5. What a pack holds

The project folder of a pack holds **every file of the project**, at any depth, with these exceptions:

* the cache folder `.lteditor` and everything in it (the lock and the rebuilt versions; LTPROJ section 3);
* leftover temporary files of an interrupted write (a name that starts with `.` and holds `.tmp-`);
* empty folders.

So the unsaved edits (`working/journal` and the other journals), `summary.json`, the backups, and any file the
writer does not know are in the pack: a program that does not know a file leaves it alone, and packs it.
A writer MUST refuse to pack a project that holds a link, because a link can lead anywhere.

A writer MUST NOT change the bytes of a file on the way in. In particular the first import of each element, and every
`.ltv` file, are packed as they are.

## 6. Leaving parts of a project out

A pack always holds a **complete, valid project**: one that opens as LTPROJ section 15 describes, in which every
version can be rebuilt and matches its SHA-256. A writer MUST NOT leave something out by not packing its files.
It makes a copy of the project, changes the copy as a writer of projects would, and packs the copy. The project
itself is not changed.

* **Attachments** (the editor calls them linked files). Leaving them out means all of them: `attachments/attachments.json`
  lists none and no attachment file is packed. `leftOut.attachments` is how many there were.
* **Versions.** A version is left out as a version is deleted from a project: the version index no longer names it,
  its folder is gone, and every version that was stored against it is stored against another version that is still
  there, so that it still rebuilds to the same bytes. `leftOut.versions` is how many were left out.

The counts tell the person who opens the pack that it is not the whole project. Nothing else in the pack says what
was left out.

The reference implementation never leaves out the first import, the version marked Original, a version a working copy
sits on, or a version a power run is linked to; and it leaves out a version a data log was recorded against only when
the attachments are left out too. These are its own rules for deleting a version, not rules of this format.

## 7. Writing a pack

1. Make sure nothing is changing the project: hold the project's lock as an importer does, or, for the program that
   has the project open for writing, put every edit on disk first and make no edit until the copy is made.
2. Copy the project folder to a private place, leaving out what section 5 lists.
3. If something is to be left out, change the copy (section 6).
4. Check the copy: it opens, and every version rebuilds to its SHA-256. A writer MUST NOT write a pack of a project that does not.
5. List every file of the copy and take its SHA-256. Refuse what a reader would refuse (sections 3, 4 and 9), and say which rule the project breaks.
6. Write the ZIP: the manifest first, then every listed file.
7. Write the pack so that there is either the whole file or none: write a temporary file beside the destination, flush it to disk, and rename it to the destination.

## 8. Reading a pack

A reader works in this order and MUST NOT put anything where projects are kept until step 6.

1. **The ZIP's list of files** (the central directory) is read and judged whole before anything is unpacked: the limits of
   section 9, the names (section 3), the compression methods, no encryption, no ZIP64, no link.
2. **Unpack** into a private temporary place. Each entry is checked against the size and the CRC-32 the list gives, and
   never unpacked past that size.
3. **The manifest**: at most 16 MiB; `format`, then `formatVersion` (section 4); then every other rule of section 4.
4. **Beside the manifest there is the project folder and nothing else.**
5. **The files**: the files of the project folder are exactly the files the manifest lists, no more and no fewer, and
   each has the SHA-256 the manifest gives. A file that does not is damaged or was changed: the reader MUST refuse
   **the whole pack** and name the file. It MUST NOT import the files that did pass.
6. **Import**: copy the project folder to where projects are kept, under a name that is free there (the reference
   implementation uses `projectFolder`, and adds ` (2)`, ` (3)` and so on when that name is taken). A project that is
   already there is never replaced or merged with.
7. **Open the copy** as any project (LTPROJ section 15). If it does not open, remove the copy and say why.

The copy keeps the project's `projectId`, so the sender's project and the receiver's copy have the same identifier.

When either count of `leftOut` is not 0, the reader SHOULD tell the user that the sender left something out.

A reader MAY be more tolerant of the container than a writer is allowed to be. The reference implementation unpacks a
pack with the reader it uses for any ZIP: it also takes `\` between the parts of a name and names in code page 437,
ignores entries for folders inside the project folder, and finds the manifest wherever it is. None of this changes what is checked in steps 3 to 5.

## 9. Limits

A reader refuses a pack beyond these, and a writer MUST NOT write one. They bound what a small file can make a reader
write to disk.

| What | Limit |
|---|---|
| Entries in a pack, the manifest included | 10,000 |
| The ZIP's list of files (the central directory) | 4 MiB |
| One file, unpacked | 256 MiB (the largest file a project keeps) |
| Everything in a pack, unpacked | 1 GiB |
| The manifest | 16 MiB |
| Parts of a `path` | 12 |
| Parts of an entry name | 16 |
| A part of a name | 255 bytes |

A project too large for a pack can still be copied as a folder.

## 10. Security and privacy considerations

* **A pack is input from someone else.** A reader MUST apply section 8 in full and in order. The names in a ZIP are the
  usual way to write outside the folder a ZIP is unpacked into: a reader MUST judge every name before it unpacks anything.
* **The SHA-256 values are not a signature.** They show that the pack arrived as it was made. They do not show who made
  it: whoever can change a file can change the manifest too.
* **The project inside is checked again when it is opened**, by the rules of LTPROJ. Passing the checks of this document
  does not make a project valid.
* **A pack holds the whole project.** That includes the client and vehicle details in `project.json`, the notes and
  comments, the export receipts, every saved version, and the paths that files were imported from on the sender's
  computer (LTPROJ sections 6, 8 and 13). A writer SHOULD tell the user so before the pack is made. Leaving out
  attachments or versions (section 6) removes their bytes; text elsewhere in the project that names them stays.
* A pack is not encrypted. Anyone who has the file can read it.

## 11. Conformance

A **conforming writer** produces packs that follow sections 3 to 7 and 9. A **conforming reader** applies section 8 and
the limits of section 9, refuses what this document says MUST be refused, and never changes a pack.

The [schema](schema/ltpack-1.schema.json) describes the manifest. It does not express the rules listed at the end of
section 4, nor anything about the ZIP or about how the manifest and the files agree; this document is right where they differ.
`python spec/tools/validate.py` checks the example manifest against the schema and against the example project it describes.

## 12. Change log

| Format number | Date | Change |
|---|---|---|
| 1 | 2026-12-31 | First version of the format. |

A change that a reader of an older number could misread raises the format number, and so does any new key of the
manifest (section 4). See [../README.md](../README.md) for how to propose a change.
