# Invalid `.ltdef` examples

Each file here breaks one rule of [LTDEF.md](../../LTDEF.md) and is otherwise as
small as it can be. They are for the people who write readers: a reader of
format 1.1 given one of these MUST NOT read it as if nothing were wrong.

`manifest.json` is the same table in machine-readable form. The scripts and
tests of this repository read it.

Columns:

* **Outcome**: `refused` means the reader refuses the whole file and reads
  nothing. `left-out` means the reader reads the file but leaves the one map or
  patch out and tells the user (reading a file with the maps that are valid in
  it is the specified behaviour for those rules).
* **Schema**: `fails` means [the JSON Schema](../../schema/ltdef-1.schema.json)
  rejects the file, so a validator catches it. `passes (reader only)` means
  the schema cannot express the rule (it needs the file's length, a count over
  several objects, a cross-reference, a formula parser or a number's spelling)
  and only a reader catches it.
* **Message**: the text the reference implementation's message contains. The wording of
  messages is not part of the format; the fragment is here so that a test of
  the reference implementation can tell the rules apart, and so that a reader
  author can recognise the rule. Where it is empty the reference implementation
  has no stable fragment worth quoting.

The reader checks are made against a target file of 1024 bytes (the length every
example here states), and no file in the project that holds the maps carries the hash given.

| File | Rule | Outcome | Schema | Message fragment |
|---|---|---|---|---|
| `not-json.ltdef` | The file MUST be a JSON text. | refused | fails | `not valid JSON` |
| `not-an-object.ltdef` | The top level MUST be a JSON object. | refused | fails | `not an LlandowEditor definition file` |
| `wrong-format.ltdef` | format MUST be the text ltdef. | refused | fails | `its "format" is not "ltdef"` |
| `missing-version.ltdef` | formatVersion with a major of 1 or more MUST be present. | refused | fails | `no format version` |
| `major-zero.ltdef` | A major version below 1 is not a version. | refused | fails | `no format version` |
| `newer-major.ltdef` | A reader MUST refuse a major version larger than the one it implements. | refused | fails | `made by a newer LlandowEditor` |
| `unknown-required-feature.ltdef` | A reader MUST refuse a file whose requires names a feature it does not know. | refused | passes (reader only) | `which this LlandowEditor does not know` |
| `requires-not-a-list.ltdef` | requires MUST be a list of text values (or null, or absent). | refused | fails | `must be a list of names` |
| `missing-definition-name.ltdef` | definition.name is required. | refused | fails | `` missing field `name` `` |
| `missing-target-length.ltdef` | target.length is required. | refused | fails | `` missing field `length` `` |
| `unsafe-definition-id.ltdef` | definition.id, when given, MUST be a safe identifier. | refused | fails | `is not a valid pack ID` |
| `duplicate-map-ids.ltdef` | Map identifiers MUST be unique within the file. | refused | passes (reader only) | `two maps share an ID` |
| `unsafe-map-id.ltdef` | A map identifier MUST be a safe identifier. | refused | fails | `has an ID that is not valid` |
| `map-missing-required-key.ltdef` | Every map MUST have mapId, name, address, columns, rows, storage and factor; a map that cannot be read refuses the file. | refused | fails | `` missing field `storage` `` |
| `map-wrong-type.ltdef` | A key of the wrong type makes the map unreadable and refuses the file. | refused | fails | `invalid type: string` |
| `map-fractional-integer.ltdef` | Whole-number keys MUST be written as whole numbers (no fraction, no exponent). | refused | passes (reader only) | `invalid type: floating point` |
| `dangling-value-table.ltdef` | A map MUST NOT name a value table the file does not have. | refused | passes (reader only) | `which the pack does not have` |
| `both-texts-and-table.ltdef` | A map has its own valueTexts or a valueTable, not both; the map is left out. | left-out | fails | `not both` |
| `bad-check-bytes.ltdef` | A check's bytes MUST be hexadecimal digits, two per byte, and not empty. | refused | fails | `is not hex bytes` |
| `empty-check-bytes.ltdef` | A check's bytes MUST NOT be empty. | refused | fails | `is not hex bytes` |
| `overlapping-memory-regions.ltdef` | Memory regions MUST NOT overlap in file offsets. | refused | passes (reader only) | `memory regions overlap in the file` |
| `overlapping-cpu-addresses.ltdef` | Memory regions MUST NOT overlap in processor addresses. | refused | passes (reader only) | `memory regions overlap in processor addresses` |
| `map-past-end-of-file.ltdef` | Every byte of a map MUST lie inside the target; the map is left out. | left-out | passes (reader only) | `runs past the end of the file` |
| `map-factor-zero.ltdef` | Without a formula the factor MUST NOT be 0; the map is left out. | left-out | fails | `factor must be a number other than 0` |
| `map-too-many-cells.ltdef` | A map MUST have at most 65536 cells; the map is left out. | left-out | passes (reader only) | `is more than the 65536 a map may have` |
| `map-formula-does-not-parse.ltdef` | A formula MUST parse; the map is left out. | left-out | passes (reader only) | `the formula for the shown value` |
| `map-bits-too-wide.ltdef` | A bit field MUST fit in the storage word; the map is left out. | left-out | passes (reader only) | `do not fit in a 8-bit cell` |
| `map-blank-name.ltdef` | A map's name MUST NOT be empty or only spaces; the map is left out. | left-out | passes (reader only) | `the map needs a name` |
| `input-names-missing-symbol.ltdef` | A map's inputs MUST name symbols the file has. | refused | passes (reader only) | `which the pack does not have` |
| `patch-runs-overlap.ltdef` | The runs of a patch MUST NOT overlap; the patch is left out. | left-out | passes (reader only) | `two runs overlap` |
| `patch-bytes-as-hex-text.ltdef` | A patch's bytes are a list of numbers 0 to 255, not hexadecimal text. | refused | fails | `invalid type: string` |
| `bad-language-code.ltdef` | A language code is 2 to 12 lower-case characters (letters, digits, hyphen), starting with a letter. | refused | fails | `is not a language code` |
| `map-fixed-axis-count-mismatch.ltdef` | A fixed axis MUST list exactly as many values as the map has columns (X) or rows (Y); the map is left out. | left-out | passes (reader only) | `fixed value` |
| `map-name-too-long.ltdef` | A map's name MUST be at most 1024 bytes; the map is left out. | left-out | fails | `the name is 1025 bytes` |
| `definition-name-too-long.ltdef` | definition.name MUST be at most 1024 bytes. | refused | fails | `the pack's name is 1025 bytes` |
| `map-address-overflows.ltdef` | The farthest byte of a map MUST be worked out without overflow; the map is left out. | left-out | passes (reader only) | `too large` |
| `rows-reversed-missing-feature.ltdef` | A map with reversed stored rows MUST require rowsReversed. | refused | fails | `reversed stored rows need format 1.1` |
| `rows-reversed-missing-version.ltdef` | A map with reversed stored rows MUST use format 1.1 or later. | refused | fails | `reversed stored rows need format 1.1` |

`minimal.ltdef` (in the folder above) is the smallest valid file.
