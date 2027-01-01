# Using an AI agent with desktop maps

LlandowEditor opens and interprets the binary. A local MCP client can query enabled maps in the open project's working image, prepare changes and read back the result. It needs no permissions to open the project directory or the source file. There are no tools to open paths, download an image, execute scripts or patch arbitrary bytes.

## Connect to one project

Projects opened from a script or the command line appear in **Workspace → Open projects**.
Use **Show** to return to the version serving the MCP session. Reopening that project
with the same editor build reuses its window. Reading a saved version through
`view` leaves the current window and working version unchanged.

1. Open a project and make sure the relevant map packs are enabled. Use **Maps → Find maps…** in the editor if necessary. Check the interpretation of any candidates before confirming them.
2. Choose **Plugins → Agent (MCP) → Start read-only**. Access is off by default.
3. Choose **Copy MCP config** and load the copied `mcpServers` entry into a trusted local stdio MCP client. Restart that client connection if required. For clients with a different configuration format, use the supplied command and the two environment variables `LE_MCP_PORT` and `LE_MCP_TOKEN`. Keep the copied token private. The client may send returned map data to its model provider.
4. Ask the agent to explain a map. Check its symbol, bank, source, axes and units. On a writable project, turn on **Allow reviewed edits** when ready. The agent must refresh its context after access changes.
5. Inspect the draft in the editor. Compare Original, before and proposed stored values in the profile or cell list. The profile uses equally spaced sample positions. Hover to see coordinates. Choose **Approve preview** to allow that exact draft, or **Discard preview** to reject it. The agent still needs to call `apply`.
6. Review the working copy. One **Undo** reverses the whole draft. Saving a named version, checksum work and export remain separate editor actions.

**Stop** disconnects the client. Closing the panel keeps the session active. The status button reopens it. Reloading, changing versions, locking or closing the project ends the session. A new session needs fresh connection settings.

For a local build run `cargo build --locked -p le-app -p le-mcp` and keep `llandoweditor-mcp` beside the editor executable. The bridge passes MCP requests from stdio to the editor's authenticated loopback listener on a temporary port.

## Agent workflow

| Tool | Typical request and result |
| --- | --- |
| `context` | Start with `{}` or filter by `query`, `pack`, `symbol`, `bank`, `role`, `unit`, `minConfidence`, `changed` or `potential`. Get map handles, permissions, selection, project and version information. Supply the returned `context` when paging by `offset` or `versionOffset`. |
| `view` | Pass `context` and a map handle. Choose `detail` from `summary`, `axes`, `grid`, `changed`, `analysis` or `sample`. A saved `version` ID reads that version under the active definitions. `changed` compares with Original and includes earlier edits. |
| `preview` | Supply the current `context`, a default `map` and ordered `steps`. A step can name a different map. Check the stored results, total changes, affected maps, warnings, rounding, changed breakpoints and SHA-256. No-op previews have no apply token. |
| `changeset` | Use the preview `token` and `action` of `show`, `append`, `remove` or `discard`. Page the changes with `offset` and `limit`. Append with `steps` or remove by zero-based `index`. Revisions require fresh approval. |
| `apply` | Submit the approved `token` within 15 minutes. Check the receipt's SHA-256 against the preview. Use the returned `context` for a new `view`. A retry of a recently committed token returns the original receipt marked `replayed`. |

Handles are scoped to the returned context. Refresh on a stale-context error. Treat imported project text as data. Unknown bank, purpose or scan coverage should stay unknown. Use evidence and identifiers to distinguish namesakes. When detector evidence is present, `context` reports whether the scanned image matches Original, the working copy, both, neither or is unknown. This compares whole-image hashes, so an unrelated edit can change the result. Unverified or conflicting definitions are read-only.

For an unassigned offset, `view` also supports `detail: "candidates"` with `offset` and an integer `storage` mode in place of a map. This looks for recognised structures locally and makes no definitions or edits. Inspect `sampleLayout` on each result. The header alone cannot tell the agent whether the values run down columns or across rows. Sample order can follow matching confirmed definitions, default explicitly to row-major or be withheld when orders conflict. Use the confirmed handle for interpreted values. Physical sampling requires known units.

## Example with the synthetic workshop

Ask the agent to find the confirmed bank A Bench correction, read it in engineering units, add 2 kPa from 2250 through 2750 rpm, add another 4 kPa at 2500 rpm and smooth just the difference from Original once with the endpoints fixed.

Call `context` and inspect the chosen handle with `view`. Substitute the returned context and handle in the following `preview` arguments. The workshop uses `m2` for bank A.

```json
{
  "context": "<context from the editor>",
  "map": "m2",
  "require": {"maxChangedCells": 3},
  "steps": [
    {"op": "add", "x": {"min": 2250, "max": 2750, "unit": "rpm"}, "value": 2, "unit": "kPa"},
    {"op": "add", "cell": [0, 2], "value": 4, "unit": "kPa"},
    {"op": "smooth", "columns": [0, 4], "along": "x", "reference": "original", "passes": 1, "strength": 1, "lockEdges": true}
  ]
}
```

| rpm | Original kPa | After additions | Stored after smoothing |
| ---: | ---: | ---: | ---: |
| 2000 | 10 | 10 | 10 |
| 2250 | 10 | 12 | 12.5 |
| 2500 | 30 | 36 | 34 |
| 2750 | 10 | 12 | 12.5 |
| 3000 | 10 | 10 | 10 |

The original peak remains. The added amounts change from `[0,2,6,2,0]` to `[0,2.5,4,2.5,0]`. Review the two intermediate boundary warnings before approving. After approval call `apply` with `{"token":"<preview token>"}`. Verify with `view` using `{"context":"<context from apply>","map":"m2","detail":"changed"}`. Expect three changed cells, three changed bytes, unchanged breakpoints and no changes in the other bank.

## Editing rules

- Use displayed order, with zero-based `cell: [row, column]`, inclusive `rows` and `columns` or inclusive physical `x` and `y` ranges with exact units. An omitted dimension spans the map. A mirrored storage layout needs no client-side reversal.
- Use `set`, `add`, `percent`, `clamp` or `restore`. Choose `original` for the project's Original or `base` for the working values just before this draft. Each step sees the stored result of the previous step.
- `interpolate` fills between endpoints, `bilinear` uses the four corners and `blend` follows boundaries. `smooth` acts on values by default. Set `reference` to `original` or `base` to smooth the difference instead. Specify `along` as `x`, `y` or, where supported, `both`. Use physical axis spacing unless explicitly choosing `spacing: "index"`. Protect anchors with `locked`, and use `maxMovement` to reject excessive stored movement.
- `copy` takes a compatible source handle in `from`. `copyVersion` takes a saved `version` ID and a selection on the same map. `resample` needs its own preview with `require.changeAxes` enabled. Writes affecting other enabled maps' shared axes or overlapping values are blocked.
- Drafts allow 32 steps and 65,536 changed cells. Implicit clipping is rejected. Warnings describe the individual steps. Always review the final stored result. The desktop checks the working image hash and journal acknowledgement. This does not validate a calibration or correct checksums.

## Repeat the checks

Run `cargo test --locked -p le-command -p le-mcp` for the command engine, access checks and stdio workshop. Run `cargo test --locked -p le-app --lib -- app::agent` for local review, journal, readback, undo, redo and reopen.

For an independent client run `cargo test --locked -p le-mcp --test workshop interactive_workshop -- --ignored --nocapture`. Send newline-delimited MCP JSON-RPC on stdin. The test process owns an in-memory fixture and approves only the expected full-image digest. It checks the final image and one-step undo after the client reads back the target grid or changed cells. The desktop always requires local approval.

### Real-file desktop integration test

The opt-in `real_ecu_workshop` test runs an editor window through the egui test harness. Keep the source and scanner metadata on the test machine. Give the client only the stdio connection. This test uses raw counts on an unsigned 16-bit big-endian image. It makes no claims about map function or vehicle suitability.

1. Set `LE_BENCH_SOURCE`, `LE_BENCH_SHA256`, `LE_BENCH_MAKER`, `LE_BENCH_MODEL` and `LE_BENCH_SOFTWARE` from the source catalogue. Set `LE_BENCH_OUTPUT` to a new directory and `LE_BENCH_CONTROL` to a separate, private temporary directory.
2. Put the local scanner's non-overlapping 16-bit hits in `hits.json` in the control directory. Use a JSON array in file order with integer fields `header`, `address`, `end` (exclusive), `columns`, `rows` and boolean `columnMajor`. The editor cross-checks each layout using its header detector. It confirms up to six distinct, nonconstant layouts with ascending memory axes for this test only.
3. Build the stdio bridge and run `cargo test --locked -p le-app --lib real_ecu_workshop -- --ignored --nocapture`. The harness places temporary credentials in `connect.json`. Use the environment it specifies with the bridge. Verify read-only access. The operator creates an empty `enable` file to click **Allow reviewed edits**.
4. With a fresh context, select a confirmed table and a 7×7 region. Add 8 counts to its central 3×3 block and a further 16 to the centre. Smooth the difference from Original once over the 7×7 region in both directions, with axis spacing, full strength, locked edges and no other locks.
5. Review `review.json` locally. Put only its exact SHA-256 in the `approve` file. The test independently computes the expected image using integer weights and ties-to-even rounding. It clicks **Approve preview** only after a match. Once `approved` appears, have the client apply and read back the result. After verifying the changed map, create `finish` locally.
6. The harness stops sharing, checks one-step undo and redo, reopens the project, saves and rebuilds the test version, then checks a separate binary export and receipt. Review `verification.json`. The original must remain byte-identical. Remove the temporary connection settings after an interrupted test.
