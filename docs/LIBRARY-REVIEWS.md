# Review checksums and saved projects

## Check changes outside checksum coverage

Open **Checksums** for the active memory. With at least one configured block, enable **Warn before editing outside checksum coverage**. The grid still shows the first uncovered byte under the cursor or in the selection after you close the dialog. For a grid, map, paste or batch proposal the editor checks the bytes that would actually change, even when the cursor is elsewhere. Review the uncovered offsets and choose **Apply once** for that proposal or **Cancel edit** to leave the whole proposal out of the journal and undo history. A later edit needs its own approval. An agent edit that would need this interactive review is refused without writing.

Export compares the proposed image with the marked Original for that memory. The checksum counts divide the changed bytes into three groups.

| Group | Meaning |
| --- | --- |
| Covered | Inside one or more configured input ranges |
| Uncovered | Outside every configured input range and known storage location |
| Storage | Part of a stored checksum or its complement |

Storage takes precedence when blocks overlap. Each changed byte counts once. A missing provider width or invalid range makes the counts provisional. If no block is configured, there is no coverage breakdown. A verified result only describes the configured checks.

For example, a sum over offsets 2 through 4 can still verify after a change at offset 6. Export flags that byte even if an enabled map explains the edit. Expand **Changed bytes outside checksum coverage** to see example offsets. In individual export, select an offset to return to the hex view.

## Review a checksum correction

Choose **Edit** on a block to change its name, covered ranges, storage or method. Enter inclusive hexadecimal ranges in calculation order, for example `10-1F, 40-55`, or choose **Use selection**. **Save block** preserves its identity. The editor keeps provider parameters when you retain the method.

Choose **Review fix** on a block. The preview lists the bytes to write and the before and after results for the selected block, dependent blocks and remaining checks. **Apply correction** makes one undoable edit and checks all blocks again. Unrelated invalid checks may still need attention. An unknown storage width, shared storage, a dependency cycle or an unsuccessful recheck prevents that isolated correction. **Verify** and **Correct** still operate on the full set.

Changes to the active image, Original, checksum settings, provider identity or permissions retire prior results and pending corrections. Verify again after the provider is available.

## Find out what a stored checksum is

Select the bytes a checksum covers and choose **Calculator…** in **Checksums**. The table shows the result of every built-in sum and CRC over the selection. To try another range, enter it in inclusive hexadecimal, for example `10-1F, 40-55`, and choose **Calculate**. Leave the bytes that store the checksum out of the range.

**Stored at** lists places in the current memory that hold the result, in either byte order, as is, inverted or negated. At most five are shown for each algorithm: places next to the range first, then the others from the start of the file. For the multipoint method the value must be followed by its inverted copy. A place marked **inside the range** is one of the bytes the result was worked out from. A block leaves its own storage out, so it usually gives another result there. A result made only of 00 and FF bytes is **too common to search**.

A match is a hint. An 8-bit or 16-bit result turns up by chance in most files, so prefer a match just after the range or a 32-bit one, and check it against a second version of the file. **Use…** fills in the new block form with the range, algorithm, place, byte order and complement. Review it, then choose **Add block**. The calculator adds and writes nothing by itself. An inverted or negated copy of a CRC is listed, but a block cannot store a CRC that way.

## Organise versions and close several editors

In **Versions**, select a version, expand **Folder** in its details and choose **Create and move**. Move another version into that folder, even on a different branch. Use the folder filter above the list, **Move out** to unfile a version and **Remove empty folder** to tidy the list. These actions leave the version parents, bytes and merge bases unchanged.

A project close or exit collects all save, overwrite, copy and discard decisions before acting on any of them. Cancelling a later prompt keeps earlier drafts. A changed editor invalidates its pending decision. Map definitions saved directly to the project remain saved. Writes to separate projects are independent. If a later disk write fails, earlier completed writes remain in place.

## Choose saved projects

In the project browser, narrow the list first. **Search versions…** and **Batch export…** use the filtered project list at the time you open the window. Reopen it to pick up changes to that list. **Saved versions** includes all saved revisions and memories. **Open match** opens the matching revision and memory.

A tick selects one saved image for export. For project field edits and consolidation, ticking any image selects that entire project once. These actions use saved records and leave unsaved grid edits out of the review.

## Compare a search result or import from it

Each result in **Search versions…** names a saved version, so you can work with it straight from the list.

- **Compare with this** opens the reference and the result in the compare window, with the reference as side A. The reference is the version you had selected in **Projects** when you opened the search, or the marked Original if you had only selected the project. With nothing selected it is the editor you used last.
- **Use as donor** opens the result and lists its maps against the editor you used last. Choose **Match maps**, or pick the destination of a map by hand, then tick the maps to bring across and choose **Send to Import changes** to review them. Nothing is written until you apply that review, and the open project must be writable.

Both open an editor for each version first. If an editor holds unsaved edits, they are part of the comparison and a note says so.

## Review a batch before writing

1. Choose **Batch export…**, tick the saved images and choose **Destination…** outside project folders.
2. Choose a filename template. The available placeholders are {n}, {project}, {version}, {element}, {id} and {hash}. The editor adds the .bin extension.
3. Choose **Preview batch**. Expand an image to see map and axis findings, changed bytes, coverage where configured, and results for individual checksum methods. An identical image in another row is flagged separately from an output name collision.
4. Clear unwanted rows, or choose **Select clean only** to keep images with verified checksums, complete coverage information, no findings and no conflicts. This shortcut clears images with unchecked methods. To resolve name collisions, go **Back** and change the selection or template.
5. Review the warning, tick the acknowledgement and choose **Export selected binaries**. Each output has a matching .bin.receipt.json file in the destination. Existing files and receipts are never replaced.

Batch checks use built-in methods. The batch runs no plugins, online requests or corrections. Use individual export for provider-backed checks. The editor checks each selected image and its review again before writing, reads the binary back and records the actual verification result. A stale row or write failure appears in **Results**. Stopping leaves completed outputs in place.

## Consolidate shared Originals

1. Use **Duplicates** to find identical memory images. Select at least two projects and choose **Review consolidation…**.
2. Check the source paths and each proposed revision. All marked Originals must agree on memory count, order, names, bytes, regions, CPU profile and address layout. Matching Flash alone is insufficient. The review checks all saved revisions, even if you ticked only a single image per project.
3. Review the **Keep**, **Duplicate** and **Renamed** entries. Identical saved memory sets with matching layouts share a revision. Different revisions with the same name receive numbered suffixes.
4. Choose **Create consolidated project…** and give the new .ltproj folder an unused name outside existing projects. The editor rechecks the sources and rebuilds the saved output for verification.

The new project has a common Original and one child per distinct additional revision. It records source projects, version IDs and save dates. The first occurrence supplies the revision notes and state. The source trees remain intact. Original branch structure, drafts, map packs, attachments, client fields, checksum evidence and receipts stay with their source projects.

## Review a field across projects

Expand **Edit project fields…** and choose one field to change across the selected projects.

- **Replace exact value** requires the current spelling and the proposed replacement. For example, replacing *Jones Ltd.* with *Jones Ltd* leaves *Jones Limited* alone.
- **Suggest missing values** requires a separate matching key. For example, choose **Client name** and match by **Client / job number**. Optionally add an independent second key such as VIN. Both projects must match every chosen key. Blank keys and placeholders such as N/A, unknown and all zeroes are skipped. Review the listed donor paths. Conflicting donors produce no suggestion. An existing name is preserved.

Choose **Preview field changes**. Review the current and proposed values, clear deliberate exceptions, then choose **Apply** for the displayed number of projects. Changes are saved independently. The editor checks the records again before saving, skips stale or locked projects and reports the outcome of each attempted update. A stop leaves completed changes in place.

## Link projects to a client

Select saved images in the search results, expand **Client directory…** and enter a name. **Create client** gives the record a unique ID. Select the record and choose **Link** for the displayed project count. Projects already linked elsewhere are skipped unless you enable replacement. Select the same record to rename it. Duplicate names are allowed and the ID distinguishes them.

The library root stores the local directory in `.llandow-clients.json`. A project stores only its link alongside its independent job fields. A moved project keeps the ID. The directory supplies the current display name when available. Use **Refresh clients** after another editor changes it.

## Restore or clear deleted projects

**Delete** in the project list moves a project to the **Deleted projects** folder. Choose the bin button beside **Refresh** to see what is there, with the date and time (UTC) of each deletion and the size.

**Restore** moves a project back into the top level of the projects folder. If its folder name is taken, it gets a number, such as *Golf (2)*. Nothing is overwritten.

To free the space, tick projects and choose **Delete permanently…**, or set the days and choose **Empty older than 30 days…**, which covers every project deleted longer ago than that, ticked or not. Both show exactly which projects will go before anything is removed. **This cannot be undone.** The editor never clears the folder by itself. A folder that holds a link to somewhere else is left alone and marked with a warning.

## Review job activity

Choose **Job activity…** in the search window. **Saves** lists saved versions, including Originals. **Exports** lists recorded export receipts. New individual and batch exports record the client ID, project name, client text and job number at export time. The activity view displays the current directory name alongside the recorded fields. Search by stable ID to distinguish clients with identical names. Saves use the current job fields. A receipt without recorded fields, from an older editor, is not read and is listed under the warnings. The CSV identifies the source of the fields. Individual grid edits are outside this history.

**Include batch receipts…** reads .receipt.json files directly inside one selected folder and only includes matching project IDs. **Projects only** returns to native records. A repeated receipt ID counts once. Conflicting copies produce a warning.

Filter by client, job, free text or an inclusive UTC date range in YYYY-MM-DD format. Tick individual rows or use **Select visible**, then export the displayed number of visible selected rows to a new CSV file outside project folders. Hidden selections are excluded. The CSV includes project and version IDs, receipt IDs, paths and recorded output hashes where available.
