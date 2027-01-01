# LlandowEditor file format specifications

Three file formats, each specified so that a program that has never seen the editor
can read and write it.

| Format | What it is | Specification | Version |
|---|---|---|---|
| **`.ltdef`** | The map definitions for **one binary file**: where each map is, how it is stored, how its numbers are shown; with value tables, symbols, fault tables and patches. One JSON file. | [ltdef/LTDEF.md](ltdef/LTDEF.md) | format 1.2 (1.0 and 1.1 are read) |
| **`.ltproj`** | A **project folder**: the binary files, every saved version of each, the unsaved edits, the maps, notes. | [ltproj/LTPROJ.md](ltproj/LTPROJ.md) | project format 1, pack schema 4 (1 to 3 are read) |
| **`.ltpack`** | A **project as one file**: a ZIP that holds a manifest with the SHA-256 of every file, then the project folder as it is on disk. | [ltpack/LTPACK.md](ltpack/LTPACK.md) | pack format 1 |

A `.ltdef` is what you exchange; a `.ltproj` is what a tuner keeps; a `.ltpack` is a
whole project sent to someone else. A project's
map packs use the same map model as `.ltdef`, so a definition can be read into a
project and a pack written out as a definition. (A map pack inside a project and a `.ltpack` file are different things.)

## Contents of this folder

```text
spec/
  README.md                this file
  LICENSE.md               licences (text: CC BY 4.0; schemas, examples, tools: MIT)
  schema/                  shared JSON Schemas: common definitions, the map model
  ltdef/
    LTDEF.md               the .ltdef specification
    schema/                ltdef-1.schema.json
    examples/              example-maps.ltdef, reversed-rows.ltdef, minimal.ltdef (fewest keys),
                           minimal-by-script.ltdef (made by tools/make_minimal_ltdef.py)
    examples/invalid/      one file per rule that refuses a file or leaves a map out, with a manifest
  ltproj/
    LTPROJ.md              the .ltproj specification
    schema/                one schema per kind of file in a project
    examples/              Example.ltproj (a complete project), minimal-by-script.ltproj,
                           reversed-rows.pack.json (an individual pack), bank-groups.json,
                           built-from-parts.versions.json (a version index with a version built from parts)
  ltpack/
    LTPACK.md              the .ltpack specification
    schema/                ltpack-1.schema.json, the manifest
    examples/              ltpack.json, the manifest of a pack of Example.ltproj
  tools/
    validate.py            checks every example against the schemas
    make_minimal_project.py  builds a minimal project from a binary, following only the specification
    make_minimal_ltdef.py    builds a small definition file the same way
    sample.bin             the 128-byte binary the two scripts' committed examples were made from
```

## Versioning

* **`.ltdef`** has a version inside every file: `formatVersion` `{ "major", "minor" }`. A change that an older
  reader could misread raises the **major** version; keys that an older reader may ignore raise the **minor** version. A
  file also lists the **features** a reader must understand (`requires`), so a file of plain maps stays readable by the
  simplest reader. A reader refuses a newer major version and a feature it does not know, and reads older and newer minor versions.
* **`.ltpack`** records the pack format in the `formatVersion` of its manifest, one whole number. A reader refuses a
  larger number than it knows, and a manifest key it does not know.
* **`.ltproj`** records the project format in `schemaVersion`. Pack files are always written as schema 4 and the
  version index as schema 2; the lower schemas of both are read.
  A reader refuses a file of a schema other than the ones the specification gives for it.
  An unsupported pack prevents opening the project, including when the pack is disabled.
* Each specification ends with a **change log**. The version of the specification is the version of the format it describes.

## Checking a file

* The JSON Schemas are JSON Schema **draft 2020-12**. Their `$id`s are URNs of the form
  `urn:llandoweditor:spec:<kind>:<number>` (for example `urn:llandoweditor:spec:ltdef:1` and
  `urn:llandoweditor:spec:map-model:1`); they are names, not addresses, and nothing needs the network. The schemas
  refer to each other by these names. A validator has to be given all the files in `schema/`, `ltdef/schema/`,
  `ltproj/schema/` and `ltpack/schema/`, and be told that each file's `$id` is its name; `tools/validate.py` shows how with the Python `jsonschema` package.
* The schemas do not express every rule (cross-references, sizes, arithmetic). The specifications are right where they differ, and mark
  the rules only a reader can check. The table in [ltdef/examples/invalid/README.md](ltdef/examples/invalid/README.md) says which are which.
* To check everything in this folder (Python 3 and the `jsonschema` package, version 4.18 or later; no network):

  ```text
  python spec/tools/validate.py
  ```

  It validates the valid `.ltdef` examples, checks that each invalid example fails or passes the schema as its manifest says, and validates every
  JSON file of the example projects (and of the editor's test projects), every `.ltv` header and every journal line with its check value, and the
  example `.ltpack` manifest against its schema and the example project it describes. It exits with 1 when
  anything does not match.
* The reference implementation's test suite reads every example with the real reader (`cargo test`), and a test opens
  `ltproj/examples/minimal-by-script.ltproj`, made by `tools/make_minimal_project.py`.

## Making a file

[ltproj/LTPROJ.md](ltproj/LTPROJ.md) section 17 is a step-by-step recipe, and `tools/make_minimal_project.py` is the recipe as a
program: Python's standard library only, under 200 lines. `tools/make_minimal_ltdef.py` does the same for `.ltdef`. Both give the same output for the same
arguments, so a change in a specification that changes their output shows up in a diff.

```text
python spec/tools/make_minimal_project.py spec/tools/sample.bin out.ltproj --edit 0x10:cafe --unsaved 0x40:0102
python spec/tools/make_minimal_ltdef.py spec/tools/sample.bin out.ltdef --map "Test map:0x20:4x2:u16LoHi:0.5:0:rpm"
```

## Proposing a change

Open an issue or a pull request in the LlandowEditor repository. A change to a format needs, in the same pull request:

1. the change in the specification text, with the change log entry and (if readers could misread it) the version raised;
2. the schema change;
3. an example that uses it, and, for a rule that refuses a file, an invalid example and its manifest entry;
4. the reference implementation changed to match, with its tests passing.

Differences between a specification and the reference implementation are bugs in one of them; report them as such.

## Licence

The specification text is CC BY 4.0. The schemas, examples and tools are MIT. Implementing the formats needs no licence. The editor's AGPL
does not apply to this folder or to files in these formats. See [LICENSE.md](LICENSE.md).
