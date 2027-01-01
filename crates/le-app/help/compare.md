# Compare and import of changes

This page covers comparing your working copy with another version or project, stepping through the differences, copying values between the two sides, importing the changes of chosen maps, and comparing several versions at once.

## Start a comparison

Choose **Compare** tab > **Compare** > **Compare with…**. The **Compare with** window has three tabs.

- **This project**: a saved version of this project, compared read-only.
- **Open editors**: another open editor. The two working copies are compared with their unsaved edits.
- **Other projects**: a project in your projects folder. Choose **Open in a window and compare**, or pick one of its saved versions.

A loose file cannot be chosen: it must be in a project first. See [Projects and versions](projects.md). Files of different length can be compared. The compare window lines them up at an offset.

Under **Reference versions**, choose what each side is measured against: Original, none, any version, or the other side.

Other ways to start:

- **Project** tab > **Versions** > **Working version**, then **Compare** on a version row.
- In the command palette, **Compare: Compare with version** followed by the version name.
- In the Workspace window, **Open projects** > **By window**: tick **Compare** in two rows, then choose **Compare selected**. The two may be from different projects.

The status bar shows what the differences are measured against, for example "compared with Original". Click it to open **Compare with**. **Stop comparing** on the **Compare** tab ends the comparison.

## Step through the differences

While a saved version is compared, these commands work against that version, not the Original.

| What | How |
|---|---|
| First difference | {key:diff-first} |
| Previous difference | {key:diff-previous} |
| Next difference | {key:diff-next} |
| Last difference | {key:diff-last} |
| The **Differences** window | {key:differences} |

When a reference other than the Original is chosen, a place can differ from the reference and not from the Original. Switch on **Steps against the Original only**, the **O** button beside the difference arrows, to stop only where the file differs from the Original. The choice is remembered, and the status line says which measure each jump used.

**Pause reference** ({key:pause-reference}) hides all difference colours and difference views for a moment and then brings the same reference back. While it is paused, the status bar, the toolbar, the map windows and the compare window say so.

The same commands are under the hex view, beside **Only rows with differences**, which hides every row without a difference. See [The hex view](hex-view.md).

The **Differences** window lists every changed run under **Byte runs**. Click a run to go there and select it. **Cells and thresholds** lists single cells. **Minimum absolute change** shortens that list only. **Restore** beside a cell puts that cell back, and you can undo it.

### Take changes to another file

The **Differences** window can save your changes as a file and apply such a file.

1. Choose **Save changes as a file…**. Give the changes a **Name** and a **Note**. Tick **Only inside the selection** to save only the changed bytes inside the hex view's selection. Press **Save…**. The file holds each changed run with its address, its original bytes and its new bytes.
2. In the other project, or on another computer, open **Differences** and choose **Apply changes from a file…**.
3. Read the list. Each run is checked against the open file: it fits, is already applied, does not fit, or lies outside the file.
4. Tick the runs you want, or press **Tick all that fit**, and press the apply button.

Only ticked runs that fit are written, as one step that {key:undo} takes back. A run that does not fit is never written. A run that overlaps checksum storage stops the apply until you untick it.

To put the selection back from the comparison reference, press {key:restore-reference}, or right-click in the hex view and choose **Restore reference**. {key:restore-original} restores from the marked Original.

## Compare several versions

**Compare** tab > **Compare** > **Compare several…** shows one table of maps across two to eight sides. A side is the working copy, a saved version of this project, or a version of another project.

1. Choose the sides. The maps of the first side are the rows, and every other side is measured against it. **Make first** changes which side that is.
2. Press **Compare**.
3. Read the table. Each column says whether a map matches the first side, how many cells differ and by how much. Tick **Only maps that differ somewhere** to hide the rest.
4. Double-click a map to see every side's values with their differences.

The window is read-only. To copy values, use the ordinary comparison of two sides.

## The compare window

**Compare** tab > **Compare** > **Compare window** shows both files with the connect bar between them. On its own **Compare** tab, **Stacked** puts A above B and **Side by side** puts A left of B. **Commands for** sets whether the ribbon acts on A, B or **Both**.

The connect bar has these parts.

- **Connect**: scroll, cursor and 2D view move together in both files, at the offset.
- **Offset**: where the other file's bytes are, in hex, such as `800` or `-1A0`. **At cursor** lines up the two cursors.
- **Find**: the arrows search the other file for the bytes around the cursor, the selection, the map under the cursor or the map of the same name.
- **Copy**: the arrows copy the selection, the map, the difference, a map's text or the notes to the other file.
- **Values as**: **Absolute** copies the values as they are. **Difference** and **Percent** carry the change over.

The map arrow opens **Transfer values**. Choose **Difference**, **Percent**, **Absolute** or **Transfer nothing**. Axes are never written.

A copy is one undo step in the receiving window. Undo it there. Nothing is copied into a read-only side, and a copy that would overlap checksum storage is refused: "Copy blocked. A cell overlaps configured checksum storage."

## Compare maps

**Compare** tab > **Compare** > **Compare maps** lists the maps of side A and where each is in B. The filters include **Changed in A**, **Different between sides**, **A only**, **B only** and **All maps**. **Offset of B (hex)** sets where B's maps are.

Double-click a row to see the map in A and B. There, **Use A's values** and **Use B's values** copy the map's values to the other side as one undo step.

To import changes, tick the rows you want, or choose **Tick all shown**, then **Send to Import changes**. Only ticked maps are imported. A map that exists only in B cannot be ticked.

## Import changes

The **Import changes** window shows each ticked map, where it goes in B, and any conflicts. **Set every map to** offers three modes, and each map can have its own.

| Mode | What B gets |
|---|---|
| **A's values** | A's values as they are |
| **Difference** | A's change added to B's original. This is the default. |
| **Ratio** | B's original multiplied by the ratio of A to A's original |

Maps with checksum, chksum, prüfsumme or crc in their name, symbol, folder or description start as skipped.

Check **Values per map** and **Preview: B before and after** first. Nothing is written until you choose **Apply to B**, which writes the preview as one undo step. Afterwards choose **Save report to B's project** or **Copy report**. The report ends: "Checksums were not corrected during the transfer. Verify the resulting image before export." See [Checksums](checksums.md).

**Independent stock…** takes a saved project folder as the baseline for A. **Use A's own reference** goes back.

If B is read-only, nothing is imported. Open that project in its own window to change it.
