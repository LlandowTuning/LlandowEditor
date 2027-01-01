# Reviewing saved versions and project tools

## Choose which changes belong in the child

1. Open **Versions → More → Combine versions…**. Pick saved versions A and B and a shared base. Choose Union, Subtract B from A or Intersection, then select **Preview changes**.
2. Resolve conflicts with **Keep base**, **Take A** or **Take B**. Clear **Conflicts only** to change an automatic choice. The source buttons apply to the entire range, including hidden pages. A field mask shows which bits belong to this decision.
3. On a known map, use **Review whole map…** to see the map name, decision count and any maps sharing affected fields. Choose a source for that map to replace all of its choices, including previous conflict decisions and changed axes. The other maps retain their independent fields. Inspect any shared decisions before saving.
4. Once all conflicts have choices, check **Merged image preflight**. Expand a finding to see examples. This review uses the proposed contents of each memory. It checks configured built-in checksums, mirror pairs and edits against the project’s Original. The byte count above the review compares the child with the selected merge base, which may differ from Original.
5. **Create version** saves the reviewed child. If a checksum fails or cannot be verified, a mirror is unresolved, an axis is disordered, a definition is invalid or a value is invalid or outside its bounds, the action changes to **Save as draft**. This keeps the exact proposed bytes and marks the saved child as Draft. Provider-only checks require verification in **Checksums** before export. A project with no configured blocks has no checksum verification.

The app rechecks the proposal and settings at save time. A changed input requires a fresh review. The version record keeps the input hashes, operation, conflict resolutions, overrides, field masks, per-map choices and preflight summary. Saving preserves the open working drafts.

### Cumulative breakpoints

A cumulative axis stores a starting value and increments or decrements. Individual words can depend on one another. If A and B change the axis differently, the review requires one source for the entire axis. It shows the decoded coordinates for each map that uses the same storage. Unrelated padding between points remains independent. To combine individual points from different branches, choose a source and use the breakpoint editor on a subsequent draft.

## Check a saved export

Batch review reconstructs each declared mirror partner from the same saved version as the selected image. The writer repeats the inspection and checks the mirror definitions and partner hashes. A changed review requires a fresh preview.

A full checksum correction works through dependent blocks in order, then verifies the complete candidate before offering any writes. An unresolved dependency cycle, overlapping checksum storage, unavailable method or failed recheck leaves the grid unchanged. Use the individual block preview to inspect a smaller group, including its dependants.

## Return to a saved search result

In **Search versions…**, choose Maps or Hex bytes. Use **Open match** on a saved image. A value match opens the map at the matching row and column. A changed stored axis or hex pattern moves the grid cursor to its byte offset. If a word view cannot address that exact byte, the grid switches to byte mode.

**Saved search matches** steps through the locations in that image with **Previous match** and **Next match**. Click the location label to return to it. An image with many hits displays a limited set and indicates truncation. Narrow the search for more precision. Changed map definitions, disabled packs, changed saved images and differing open drafts prevent stale navigation.

## Configure the project toolbar

Open **Review tools → Project toolbar…** in the editor. Add **Compare**, **Mirror review**, **Preflight** or a saved edit sequence. Use **Up**, **Down** and **Unpin** to arrange the buttons. The project stores them in `project-toolbar.json`. A read-only project can display existing pins.

- **Compare** opens the normal comparison picker.
- **Mirror review** opens Memory explorer at Mirror ranges.
- **Preflight** checks the active working image against Original and requests checksum verification. **Refresh checks** updates the snapshot after edits or configuration changes.
- A sequence pin opens the normal simulation. Review the proposed changes before selecting **Apply reviewed sequence**. Changing a sequence, even under the same name, invalidates its pin. Missing definitions, different starting values or a changed named state can disable a sequence. Switch to the correct memory or pin the revised sequence after review.
