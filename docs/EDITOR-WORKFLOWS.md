# Comparing, transferring and reusing edits

See [map surfaces](MAP-SURFACES.md) for physical spacing, point editing, breakpoint encoding and read-only map chains. See [editing and searching](EDIT-AND-SEARCH.md) for restore keys, saved searches, interpolation, fills and scale fitting. [Library reviews](LIBRARY-REVIEWS.md) covers checksum coverage, batch output, consolidation, metadata and job history. [Analyser](ANALYSER.md) covers traces, filters, fitting and live capture.

## Choose a version and memory

Open a saved version in an editor. Multi-memory projects have a **Memory** selector in the status bar. Check the element name and byte count before editing. Changing memory submits pending edits to the current draft, closes its map windows and comparison, and starts a new undo history for the selected memory. You can return to the previous memory without saving a new version. Save a version to preserve the edits across all elements.

Use **Open projects → Sessions…** to name a set of editors. A session stores the project and version identities, selected memory, open maps, cursor positions, window placement and comparison settings. Restore reuses existing editors and leaves unrelated windows open. Sessions omit standalone files. Missing or changed projects are reported. Draft recovery remains separate.

## Read the figures of a selection

With cells selected, the status bar shows their count and address range, then the minimum, maximum, mean and sum. The figures are decimal and use the current cell width, sign, byte order, factor and offset. They cover the current values, even while the grid shows the Original or a difference. Point at the text to read them with the unit, the sum before the factor and offset, and the 8-bit and 16-bit sums of the selected bytes. In a narrow window only the count and range stay on the bar, and the rest is in that hover text. Above 1 MiB of selected bytes the bar says **count only**.

## Look before you define or change

- **Preview selection** (right-click a selection in the hex view, or **Maps → Preview selection**) shows the selected bytes as a table, a 2D graph, a 3D surface or slices, without defining a map. Change the value width, byte order, sign and number of columns and the views redraw. Nothing is written. **Define as map** takes the shape to the new-map form.
- The **Data inspector** (**Hex view → Panes**) reads the bytes at the cursor as every integer and float type in both byte orders, and as binary and text. Where the Original differs it shows that reading too. Click a value to copy it.
- Hold **O** to see the original values, or **C** to see the difference, in the hex view and in a map window. Let go and the view is as it was. Both keys can be changed in **Preferences → Keys**.
- **Split view** (**Hex view → Panes**) shows the open file twice, one pane above the other, so the same data can be seen in two places or two layouts at once. Each pane keeps its own position, cursor, selection and data view; edits and undo are shared. Click a pane or press **F6** (**Other pane**) to make it the active one, drag the bar between the panes, and use **Close** on the bar to go back to one view. The split is not saved with the project.
- **History** (**Hex view → Panes**) lists every undo step with what it changed, where and when, and marks the step the file is at. Click a step to go back or forward to it in one move. Undone steps stay listed in grey until the next edit. In Workspace the window can also show the history of map-definition changes, which all open versions of the project share.
- Bookmarks with labels mark places to come back to: **Ctrl+F2** sets or clears one at the cursor, **Alt+PageDown** and **Alt+PageUp** step between them, and **Ctrl+Shift+B** lists them. They are saved with the project. The numbered bookmarks 0 to 9 work as before.

## Compare values and transfer cells

1. Link two editors or choose a saved version as a read-only comparison. In the compare window, the **against …** menu in each side’s title chooses what that side is measured against: its Original, another saved version of its project, the other side, or nothing. For example, show a donor’s Stage 1 against the donor’s Original beside your own working copy.
2. In **Compare maps**, check the match and any alternatives. A definition can be present on only one side. Choosing a pair is separate from changing its values.
3. Check the byte and value columns independently. Each side uses its own storage and conversion. For example, two raw values of 50 with factors 1 and 2 represent 50 and 100. Raw values of 100 and 50 with those factors represent the same physical value.
4. Double-click the row to compare the tables, curves or surfaces. **Scale A** and **Scale B** select the conversions for that window and its copy buttons. The main report continues to use the stored definitions.
5. For a reviewed transfer, tick the donor maps and choose **Send to Import changes**. Review the references, output units, breakpoint units, axis policy, recipient edits, exclusions and proposed bytes. Confirm any required unit conversion explicitly. Apply once and review the report. **Apply to B** writes exactly the preview on screen. If the preview was worked out again before the click, for example because a checksum block was added, nothing is written and the window asks you to review it again.

A definition whose cells run past the end of its own file has no complete values to look for, so it is never matched by its bytes or its axes. The rest of the list is not affected. Correct the address or the size of the map to compare it.

The quick map command copies only map cells. It preserves stride gaps and other fields in the same word. Without a comparison match it needs a defined map at the aligned destination. An incompatible or ambiguous pair requires review. Explicit byte selections and difference runs are raw operations.

| Choice | Map calculation |
| --- | --- |
| Absolute | Copy the donor values into the recipient's representation. Quick copy includes the whole map. |
| Difference | Add the donor's change from its Original to the recipient's Original. |
| Percent | Multiply the recipient's Original by the donor's ratio to its Original. A zero denominator or an unsuitable quantity blocks the transfer. |

For example, if the donor went from 100 to 110 and the recipient went from 80 to 84, a map difference gives 90. Repeating the command still gives 90. Relative transfers of raw byte selections apply the source change to the current target bytes and can accumulate. If a raw copy would change an edited cell, clip a value or skip a zero denominator, check the preview. Repeat the same Copy command to accept it. A further edit invalidates that preview.

The search arrows of a comparison look through the whole other file. You can go on working while they do: the bar shows **searching…** under **Result** and the files line up when the place is found. Another search, another offset or another tolerance stops the one that is running. If either file changes in the meantime, the search ends and asks you to start it again. The places found stay in **Result** while you step through differences or copy in the compare window.

With **Warn before editing outside checksum coverage** ticked in the receiving project, a copy that touches bytes outside checksum coverage waits for your answer in that project's window. The comparison says that the copy is waiting. It lands as one undo step when you choose **Apply once**, and the comparison then says that it was written. **Cancel edit** writes nothing. This applies to raw copies, map copies, **Transfer values** and **Import changes**.

A word that overlaps configured checksum storage is protected even if just one of its bytes would change. The editor also flags checksum-like map names for review. When a configured routine's storage width is unavailable, resolve the missing routine before transferring cells.

A relative transfer evaluates the recipient's marked Original at the current breakpoints. If the breakpoints changed, the editor interpolates within the original range and refuses extrapolation. A change from 20 at X=10 to a resampled 25 at X=15 is already accounted for before applying a donor change of +2. The proposed result at X=15 is 27. A one-count difference stays visible even near two billion counts.

Review missing output and physical-axis units. Unitless index axes are distinct from physical breakpoints. A pair of empty labels cannot establish a ratio. Percent requires a suitable quantity, such as an explicitly labelled ratio, and a valid denominator.

### Step through differences against the Original, and pause the reference

With a reference other than the Original chosen, a place can differ from the reference and not from the Original. Switch on **Steps against the Original only** (the **O** button beside the difference arrows) and first, previous, next and last difference stop only where the file differs from the Original. The choice is remembered, and the status line says which measure each jump used.

**Pause reference** (**Shift+P**, on the toolbar and the **Hex view** tab) hides all difference colours and difference views for a moment, as if the file were compared with nothing, and then brings the same reference back. While it is paused, the status bar, the toolbar, the map windows and the compare window say so. Plain **P** still switches the 2D view.

### Compare several versions

**Compare → Compare several…** puts two to eight sides in one table: the working copy, saved versions of the open project, and versions of other projects that have the same memory. The maps of the first side are the rows and every other side is measured against it. Each column says whether a map matches the first side, how many cells differ and by how much. **Only maps that differ somewhere** hides the rest. Double-click a map to see every side's values with their differences. The window is read-only: to copy values, open the ordinary comparison of a pair.

### Compare switch meanings

Named switches compare by their labels. A transfer needs one unambiguous code per state on both sides. Review a code change explicitly, for example **On** stored as 1 in the donor and 0 in the recipient. An already enabled recipient stays unchanged. Use absolute transfer without interpolation. Missing, duplicate and ambiguous labels require a definition review.

### Use a separate stock project

1. Open the edited donor as A and the recipient as B. In **Compare maps**, select the definitions to transfer and choose **Send to Import changes**.
2. Choose **Independent stock…** and open the saved stock project. Choose its version and memory. Review the stock definition for each donor, including any unmatched or manually selected entries.
3. For **Difference**, the proposed value is B’s reference plus the difference between A and stock. Review the axis policy for this selection. With interpolation the editor evaluates A and stock independently at B’s coordinates. Out-of-range points cannot be extrapolated.
4. Review skipped matches, edited recipient cells and proposed changes. Only B receives the accepted changes, as one undo step. The editor rechecks the stock inputs and records the source hashes in the report. **Use A’s own reference** returns to the two-project workflow.

## Review working memories

The review tools are in the **Review** group of the **Project** tab.

- **Memory explorer → All memories** shows the current working bytes in project order. Every row carries the element ID and a local hexadecimal offset. Select an offset or named region to jump into the editor. Regions in packs shared across multiple elements are omitted when the region owner is unclear.
- In **Mirror ranges**, choose the source and destination memory, offsets, length and name. Enter offsets and length in hex. **Preview pair** checks one rule without saving it. **Save pair** records a rule in the project. **Check all pairs** compares saved ranges on demand. Working bytes change only after you review the destination and choose **Copy**. The two ranges cannot overlap or touch configured checksum storage. A copy is one undo step in the destination memory.

Saved pairs are also checked while the memory explorer is closed. Click **Mirrors differ** in the status bar for the first mismatched offset and values. Restoring matching bytes clears the warning. **Mirrors unchecked** means a check could not finish. Automatic comparisons scan up to 128 MiB of declared pairs in total. Check additional pairs individually.

Export review compares the proposed active output, including export-only checksum changes, with its paired working bytes. Review any divergence before proceeding. No automatic copy happens on edit or export.
- **Follow cursor in editable map** opens a single editable window when the cursor is over a confirmed map cell. Move over padding, an overlap or a gap to clear the transient window. Existing pinned windows stay open. Choose **Pin this map** to keep the current table. An unfinished edit also pins it.
- **Change report** writes a new local PDF. It compares the active working image to the marked Original. Select ranges in hex to limit the map plots and byte details. The optional client fields default to off. Project, version, memory and map names remain visible. Plots show the first 128 changed raw fields per map in display order. Details are limited to 256 maps and 4,096 byte differences. The report identifies truncated lists.
- Whole-image coverage uses the current checksum configuration. Export evidence comes from the latest receipt with the same working base, memory ID, length and image SHA-256. Export-only corrections can give the emitted file a different image hash. In that case the report for the working copy cannot claim that result. An unchecked report is not evidence of successful verification.

Online diagnostics identify the active memory and use its current working bytes. Changing the version, Original, memory or working image invalidates an outstanding reply.

## Check the actual output

In **Checksums**, choose the unmodified ECU read and confirm its origin only if you can attest to it. The editor compares that read with the selected memory's Original and records the matching hash and declaration locally. The declaration is operator evidence. It does not establish manufacturer certification. A different Original requires matching evidence of its own.

The checksum indicator on the status bar follows your edits. A change to a byte that a block covers, or to a stored checksum, shows **checksums changed, not checked** at once. About a second after the last edit the built-in blocks are checked again in the background. Edits elsewhere leave the result alone, and undoing back to the checked bytes brings it back. The automatic check never corrects anything, and it does not run for a block that uses a plugin's or extension's method: choose **Verify** for those. **Check again by itself after an edit** in the Checksums window switches it off.

To set up the same blocks in the next file of an ECU, save them as a profile: **Checksums → Profiles → Save as profile…**. **Apply profile…** checks the profile against the open file before it adds anything. It says whether the profile is very likely the right one, lists each block that does not fit, and asks for an extra tick when none of the checksums is right. Applying only sets up blocks: no checksum is corrected and no byte of the file is written, and one step takes the blocks out again. **Blocks from a table…** adds the blocks that a multipoint table in the file lists, from the table's address, its number of entries and its base address, after a preview.

Review the checksum results in the export dialog. Choose whether corrections belong only in the output or also in the working image. Inspect the receipt for the file actually written. Verification reads back the emitted image, including decoded records or recombined chip files. Treat failed or unchecked entries as unresolved. Online checks use the account and approval flow separately.

## Lock a finished version

In **Versions**, choose **Mark as finished (locked)** on a version you have delivered. It shows a padlock. It cannot be saved over or deleted, and the project cannot change size, until you choose **Unlock…** and confirm. The lock is the version's State text, so editors up to 0.0.12 show it and keep it, but do not enforce it.

## Build a version from parts

Keep each change as a version of its own, made from the same base, and let the editor put them together. In **Versions** choose **New version from parts…**, choose the base, name the new version and tick the parts in order. **Preview changes** shows each step; where two parts change the same bytes, you choose which to keep. The new version is a child of the base and remembers its list of parts.

When a part changes later, the version says **Out of date**. **Rebuild…** makes its image again from the base and the parts as they are now. Earlier choices are used again where they still fit, and the editor asks where they do not. The version keeps its name, notes and linked files. A built version cannot be edited by hand; **Detach…** makes it an ordinary version that keeps its image and can no longer be rebuilt. If a part was deleted the version cannot be rebuilt, and its image stays as it is.

## Combine saved versions

Choose **Versions → More → Combine versions…** and select a common saved base plus A and B. Preview the result. **Union** keeps changes from either version. **Subtract B from A** keeps A-only changes. **Intersection** keeps changes shared by both versions. Known map fields and stored breakpoints are compared as units. When two revisions change different bytes of the same 16-bit value, choose A, B or the base for that value. Independent packed fields can merge even within the same byte. Unclaimed bytes use raw difference runs. Review the element and address range before creating the child version. The saved inputs and both working drafts remain unchanged.

See [reviewing saved versions and project tools](MERGE-REVIEW.md) for whole-axis decisions, overriding automatic choices, draft preflight, navigating saved search hits and pinning reviews to a project toolbar.

## Review changes and protect maps

- In **Differences**, choose **Cells and thresholds**. Set the minimum absolute change in the current grid units. The header still counts all changed bytes. Click an address to select a whole cell. **Restore** changes only that cell to the value from the comparison source named in the heading.
- To take changes to another project or another computer, choose **Save changes as a file…** in **Differences**. It writes every changed run, or only those inside the selection, with its address, original bytes and new bytes, under a name and a note. **Apply changes from a file…** shows each run against the open file before anything is written: it fits, is already applied, does not fit, or lies outside the file. Only the ticked runs that fit are written, as one undo step; a run that does not fit is never written, and a run that overlaps checksum storage must be unticked first. The file is an ordinary `.ltdef` 1.2 that holds one patch, so it adds no format.
- **Make patch** records changes against the marked Original. Removal uses the patch's own preimage when one is supplied and the marked Original otherwise. A temporary comparison has no effect on either choice. Conflicting runs need a fresh review after a document, pack or definition change. An override cannot write configured checksum storage.
- **Simple** hides advanced entries. **Protect advanced maps** is an independent personal setting saved for the ECU family, or just the project when the family is unknown. Use **All** to inspect protected maps. Grid writes to their storage bytes and stored breakpoints are blocked, including paste, mixed batches, raw edits, agent edits, undo and redo. Shared bytes are protected in full. This preference does not restrict editing definitions, switching versions or creating a separate corrected export. It is a local editing aid.

## Convert map and axis units

Display, batch conversion, comparison, transfer and telemetry share a conversion catalogue. For example, 10 m/s and 36 km/h represent the same speed. Verify the physical quantity, especially pressure reference and absolute temperature versus temperature difference, before choosing a percentage operation.

1. Select maps and open **Edit properties… → Convert units and scaling**. Type the exact source unit label and the desired unit, for example **kPa** and **bar**. Select **Values**, **X** or **Y**.
2. Check scaling, limits, step sizes and the affected axes. The conversion applies to matching fields. A pressure of 100 kPa becomes 1 bar with the same stored count. For temperatures the offset is adjusted too. Fixed axes receive converted values. Stored axes keep their raw bytes.
3. Untick any unwanted maps. Disabled, read-only or unrelated definitions are skipped. Matching custom formulas, discrete labels or index axes require separate review. Apply the checked definitions together. Undo restores the previous scaling for every changed pack.

For a spelling correction choose **Properties** and edit the label. Alternative display scales and source metadata keep their original meanings.

## Review an edit sequence

Select up to 4,096 cells across whole maps and choose **Edit sequences…**. Add up to 64 steps using fill, addition, percentage, named state or an inclusive bounds check. For example, fill a table with 7, set a switch to a saved state and check that the table remains in the range 5 to 10. A named state can target any subset of the selected maps.

**Simulate all steps** uses the result of each preceding step. Failure identifies the step and leaves the entire image untouched. Inspect the resulting byte runs, then choose **Save sequence** for later replay or **Apply reviewed sequence** for one undoable edit. Saved sequences live in the project. Select the same maps to load one. Their beginning raw fields and definitions must still match. Changing shared table labels, ranges or the fallback also invalidates dependent states. Recapture affected states before use.

## Work with existing maps

Select one or more confirmed maps and choose **Named states…**. Enter one raw field value per displayed cell in row order. Spaces separate cells, `0x80` means 128, and a dash preserves a cell. For example, define On as `1 -` for a two-cell map and `0x80` for a second single-cell map. Save a uniquely named state, preview its changed bytes and choose **Apply reviewed state**. A single Undo reverses the whole change. **Custom** means the current values match no saved pattern.

Select the same maps to recall their states. The editor rejects ambiguous patterns and names, stale definitions, overlapping bits, changes outside the permitted bounds, and configured checksum storage. Signed packed fields use their low bits. A two-bit signed field accepts `3` as the bit pattern for -1.

- Filter **Unsaved** to compare against the working version's saved bytes, independently of the current comparison reference. Stored axes count toward every map that uses them.
- Use **Copy with axes**, then paste into a destination table. Review the values and any shared breakpoint users. Use **Paste values only** to preserve destination breakpoints or **Paste values and axes** to include eligible axis changes in the same undo step.
- Use the window's scale selector for raw counts or a named conversion. Define alternate scales under **Named scales** in map properties. Check the displayed expression and inverse before adding one. A locked conversion or a scale that cannot safely enforce the native bounds stays read-only.
- Ctrl-click or Shift-click to select multiple maps. **Edit properties…** previews labels, folder and precision together. Changing a unit label does not convert stored values. Apply the checked definitions as one undo step.
- To give maps the properties of one that is already right, right-click it and choose **Copy properties…**. Tick what to copy: storage, scaling, unit, precision, value table, folder, or an axis's source or scaling. Then select the other maps and choose **Paste properties…**, or right-click a single map. The preview lists each property as old → new. It warns when a map changes size, newly overlaps another map or keeps limits meant for the old scaling. A map that would run past the end of the file, a read-only map and a map in a source pack are left out. Untick any others you do not want. The paste is one undo step and changes definitions only.
- To define maps that lie one behind another, tick **Then select the space after it** in the define dialog. Each time you choose **Create**, the cells right behind the new map are selected, with the same size and data type, ready for the next one. The new map is not opened. The editor remembers the tick.
- To make a whole row of maps at once, right-click the first one and choose **Create several maps…**. Set how many new maps you want, the spacing in hex bytes from one start to the next (at first, one straight after the other), the folder and the name. `{n}` in the name stands for the number. A first number of `01` gives 01, 02, 03. The list shows every address and name and warns of overlaps with other maps. Maps that run past the end of the file cannot be created. Axes read from the file are shared by all the maps. The whole run is one undo step.
- Give the values of a table colours in **Map manager → Value tables**. Each line is `number = text` or `from..to = text`. Before the `=` you can add a colour, a tooltip in quotes, or both: `7 #FF8800 "Stays in third" = Limp home`. Write a quote inside a tooltip as `""`. The map window fills a cell with its value's colour in place of the low-to-high colours, and shows the tooltip when you point at it. **By change from the original** and **No colours** leave the table's colours out. Existing tables read as before.
- To move a map that is defined in the wrong place, click it in the map list so that all its cells are selected, then hold **Alt** and drag it in the hex view. The pointer becomes a hand over a map you can take. Hold **Ctrl** when you let go to leave the map and put a copy there. For a map that is not selected, right-click it and choose **Drag map**, move the mouse and click. The new place is outlined as you go, in whole cells of the view, and the status line names the map. Axes stored in the file keep their distance from the map. **Esc** leaves it where it was, and so does a drop where the map or an axis would run off the file. A move or copy is one undo step. It changes the definition only, never the bytes. Without **Alt**, dragging selects cells as before, inside a selected map too. When several maps lie on the same cells, the one picked in the map list is moved. The status line says when the map now overlaps another map, and when an axis it took along is also read by another map, which keeps reading it at the old place. A map in a source pack cannot be dragged.
- Select two maps and choose **Base + trim…** for a read-only sum or product. Breakpoint values and units must align. Hover over a cell to see both operands. A percentage multiplier of 110% means 1.10.
- A joined table shows maps that belong together as one table in a window of its own: halves that lie in separate places below each other or side by side, or a map of high bytes with its map of low bytes as one 16-bit number. The parts stay separate maps in the list, in comparison and in export. A line marks where one part ends and the next begins, and the status line names the part and address of the cursor cell. Typing, steps, restore, paste, **Interpolate** and **Smooth** work across that line, with the keys of a map window. One edit is one undo step, however many parts it reaches, and only the cells that change are written. **Copy** and **Copy with axes** give the block as a map window does. A paste takes values only: text with axis headings is refused, because breakpoints are changed in each part's own window. Values that would be clipped wait for **Apply anyway**. The whole table is read-only when the project is, or when one part is locked or lies in a source pack.
- To make a joined table, select two or more maps in the map list and choose **Join as one table…**. Put the parts in order, choose whether they lie below each other, side by side, or are the high and low bytes of one number, and give the join a name. The dialog shows the joined size and first values, or says why the maps do not fit together. **Joined maps…** lists the joins saved with the project, to open, rename or forget, and marks a join that needs review when one of its maps is missing. A joined table is also read-only when one part is kept in step with a bank group.
- Maps with the same rows and columns, such as the copies of one map for each gear or cylinder, open side by side in one window: select them and choose **Open side by side**, or press **Group side by side** in the window of a map that belongs to a bank group. The cursor and the selection stand on the same cells in every map, and the status line shows the value in each with the smallest and the largest. **Mark where they differ** tints the cells that are not the same everywhere. A typed value changes only the map the cursor is in. Up to 8 maps fit; maps of different shapes are refused with the reason.
- Select known banks and choose **Bank groups…**. Pick the source and exclude deliberate variants. A saved group warns on divergence. **Review differences…** opens a preview where you choose target banks and individual cells. Group membership is stored in the project’s `bank-groups.json`.
- Tick **Keep in step** on a bank group to edit its members together. An edit of one member's cells in its map window is then listed for every member first, and written to all of them as one undo step. If one member cannot take the edit, nothing is written and the reason is shown. Edits made any other way are not copied, and the group shows as differing as before. Once a group is changed in this version, editors up to 0.0.12 cannot show the project's bank groups; they report a warning and leave the file alone.
- Flag maps **To check** or **Done** while you work through a file: from the map's window, from the right-click menu of the map list (for several selected maps at once), or with **Ctrl+Shift+T** and **Ctrl+Shift+D**. The list shows a count such as "12 to check, 30 done", and its filter can show only the maps still to check or those not done. Flags are saved in the project's `map-flags.json`, outside the undo history.
- A map window's selection need not be a block. **Invert selection** (**Ctrl+I**), **Select values…** (every cell whose value lies in a range you type) and **Select changed cells** are in the **More** menu, the right-click menu and the command palette under **Map window**. Typing, stepping, restoring and copying then work on exactly the outlined cells. **Copy X axis** and **Copy Y axis** give an axis as one line; **Set X axis…** and **Set Y axis…** take a line of breakpoints, with a preview before anything is written. **Transpose** turns a map's table: rows become columns, and Undo puts it back.
- To name potential maps from maps you know, right-click a finished map and choose **Create rule from this map…**. **Apply naming rules…** shows what the rules would call the potential maps; apply the names you tick as one undo step. A map that fits two rules is left alone, and nothing is marked as confirmed. **Learn axes from this project** remembers how confirmed maps describe their axes, and **Apply learned axes…** offers the same description for undescribed axes with identical breakpoints. Rules and learned axes are kept on your computer (`map-labels.json` in the settings folder); rules can be exported and imported.
- In **Map manager** and **Item summary**, click a column heading to sort by it; a second click reverses the order and a third puts it back. In a potential map's window, **Confirm and next** and **Dismiss and next** settle the map and show the next potential one.
- In **Edit selected maps…**, save a reviewed operation for reuse. Open **Saved edits…** on a known definition in another project to review applicability. Check the map identity, units and expected values. Already-applied changes and unresolved matches are shown before any write.

## Search and export saved work

Use **Search versions…** in the project browser to search saved projects for definitions, values, changes or matching byte ranges. **Open match** opens the selected version and memory. Compare hashes to distinguish identical images from partial matches.

**Duplicates** and **Similar images** do not open every project. After the project list refreshes, the editor fingerprints the saved images of the projects folder in the background and shows how many projects are left beside the list's status. Until that first pass has finished, the search window says that the results may be incomplete. Similar images lists only the closest candidates, which are the ones it reads.

**Batch export…** works on the selected saved images. Review the destination and filename template before writing. Resolve duplicate or existing names first. Each binary has its own JSON receipt. Batch verification uses built-in checks. Use individual export for provider-backed verification. The batch runs in a window of its own with progress and a result for each file; stop it between files, and copy or save the results when it ends. It goes on if you close the search window.

**Update projects…**, above the project list and under the search results for ticked projects, runs upkeep jobs over many projects in one pass: check that every project opens and its saved versions and linked files are intact, verify checksums on every saved version, refresh the details the project list shows, move projects saved by an older version to the current format (the old files are first copied into the project's backups folder), and tidy vehicle fields. **Preview** shows, project by project, what each job would do or why it would be skipped; nothing changes until **Start**. Projects that are open, read-only or changed since the preview are skipped with the reason.

The project list can be saved as a CSV file with **Export list as CSV…**: the projects as shown, in the current order, with all their details and your own project fields. Map values can be saved as CSV with their axes, name and unit, from a map window (**More → Export as CSV…**) or for one or more maps from the map list. A map, the hex view (the rows in view or a selection) and the change report can be printed or saved as a PDF; a printed map looks as its window shows it, with changed cells marked.

To keep a copy of the whole projects folder on another disk, see [Back up and restore the projects folder](BACKUP.md). To send one project as a single file, or to import a folder of binaries or a ZIP, see [Importing files and finding maps](IMPORTS.md).

## Use measured data

To review a dyno run, open a compatible recording in the [Analyser](ANALYSER.md). For a run linked to a saved version, check the [recording and binary fingerprints](PROJECT-FORMAT.md#links-to-remote-dyno-runs) before comparing measurements.

Choose a project in **Projects** to open **Data logs** without opening an editor. Use **Add log…** to review the tested version and memory. [Project recordings](ANALYSER.md#keep-recordings-with-a-project) explains native storage, existing attachments and working drafts.

Choose **Analyse** on a map. Verify the channel source, identifier and units for each axis and the measured value. A child version can reuse a verified binding after review. Save an older binding once to record the identifying information. Resolve multiple possible sources explicitly.

For an adjustment worksheet, see [review measured adjustments](ANALYSER.md#review-measured-adjustments). Use the measured overlay to compare the observed height against the map surface at the same coordinates. Check the signed difference and the measurement delay. In the Analyser, pin up to 12 live or recorded channels and save the gauge layout for reuse.
