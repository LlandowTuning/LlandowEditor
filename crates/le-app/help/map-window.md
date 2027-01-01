# The map window and editing

This page covers the window a map opens in: its views, how to change values and breakpoints, copy and paste, and what is refused. To find or define a map, see [Finding and defining maps](maps.md).

The keys inside a map window are fixed. They cannot be changed on the Keys page. The two keys you hold for a quick look are the exception; see below.

## Opening a map

Double-click a map in the **Maps** panel, or double-click its bytes in the [hex view](hex-view.md). Each map gets a desktop window of its own. A single value opens as a small card.

## The header and the views

- The arrows **Previous map** and **Next map** (PgUp and PgDn) step through the pack.
- **Analyse** links the map to the Analyser.
- **Units**, or **Scale**, chooses the value scale, such as **Definition** or **Raw**, and the display units for this window.
- **Checkpoint** keeps a restore point.
- The **i** button shows the map's description and comment under the header, so you can read what the map is for while you change it. Long texts show four lines and scroll. **Edit…** opens the map's properties to change the text.
- **Transpose** swaps the map's rows and columns. Undo puts them back.
- A potential map has **Confirm and next** and **Dismiss and next**. See [Finding and defining maps](maps.md).

The toolbar shows **Table**, **2D** and **3D**. The 3D view needs at least two rows and two columns. Drag the bar between the table and the graph to share the room.

The display buttons show the values as **Current**, as the baseline, as **Difference** or as **Percent**. **Cell colours** offers **By value, low to high**, **By change from the original** (raised cells red, lowered cells blue), **By percent change from the original** and **No colours**. The colours themselves are set on the **Colours** page of the settings.

For a quick look, hold {key:peek-original} to see the original values, or {key:peek-difference} to see the difference. Let go and the window is as it was.

The status bar shows the cursor's place on the axes, its value and its change. For a selection it shows the smallest, largest and mean value and the sum.

Alt+wheel makes the table's text larger or smaller. **More** > **Normal text size** puts it back.

## Selecting and typing

Click a cell. Drag or Shift+click for a block. Ctrl+A selects everything. Esc clears the selection.

A selection need not be a block. The **More** menu and the right-click menu have:

- **Invert selection** (Ctrl+I), which selects every cell that is not selected now.
- **Select values…**, which selects the cells whose value lies in a range you type.
- **Select changed cells**.

Typing, stepping, restoring and copying then work on exactly the outlined cells.

Type a number and press Enter. Every selected cell takes it. A comma works as the decimal point. Double-click a cell to edit its present value.

| Key or button | What it does |
|---|---|
| `=` | Sets a value |
| **+** button | Adds |
| `*` | Multiplies |
| `%` | Changes by a percentage |
| R | Rounds to a number of decimals |
| L | Limits to a range, typed as `10..90` |
| + or - alone | Steps the selection up or down |
| Ctrl with + or - | Takes a coarse step |
| Shift+wheel | Steps the selection, one notch a step |

If values will not fit the storage type, a note says how many cells would be clipped. Press Enter again to apply anyway, or Esc to leave it.

## Tools for the selection

**Interpolate** offers **Horizontal**, **Vertical** and **Both directions**. Select at least three columns, three rows or 3 × 3 cells. The outer cells stay.

**Smooth** moves each selected cell towards its neighbours. **Smoothing options** beside it sets **Strength**, the direction and **Keep edge cells**. The S key always smooths at 100 % in both directions.

**Restore** (F11) puts the selected cells back to the original. Shift+F11 restores them from the comparison reference.

The **More** menu holds:

- **Restore map**, for the whole map.
- **Fill selection…**, with a formula or four weighted corners. **Preview fill** comes before **Apply fill**.
- **Resample…**, which works the values out again on new breakpoints.
- **Evaluate map chain…**, which traces linked lookups without editing.
- **Show in the hex view**, which goes to the map's first byte.
- **Export as CSV…**, which saves the axis values and the cells as shown, for a spreadsheet.
- **Print…**, which prints the table as shown or saves it as a PDF. See [Exports and reports](exports.md).

## Copy and paste

Ctrl+C copies the selection for a spreadsheet. **More** > **Copy with axes** adds the breakpoints as the first row and column. Ctrl+click marks single cells for copying only. **Copy data…** copies a labelled report of **Stored values**, **Measured mean**, **Mean error** or **Sample count**.

Ctrl+V pastes at the cursor cell. Ctrl+Shift+V opens **Paste special…** with a preview. Under **How**, choose **Replace**, **Add**, **Percent**, **Add to Original**, **Only where higher** or **Only where lower**. Then press **Paste values only** or **Paste values and axes**. A paste between maps with different units is stopped. A single copied number pasted onto several selected cells fills them all, as one undo step.

## Breakpoints

Click a breakpoint in the top row or the left column of the table. Type the new value and press **Apply**. The box names other maps that read the same bytes. An axis that is not read from the file is changed in **Properties** instead.

To copy a whole axis as one line for a spreadsheet, choose **Copy X axis** or **Copy Y axis**. **Set X axis…** and **Set Y axis…** take all breakpoints typed or pasted in one line, and show what changes before anything is written.

## The 2D and 3D views

In **2D**, each row is a line. Click a point to move the cursor. Drag a point up or down to change it. The drag stops at the map's bounds. **Overlay** shows only the selected rows or columns, each in its own colour. **Pin row** draws one row dashed.

In **3D**, choose **Index** or **Physical** spacing. With **Rotate**, a drag turns the surface. The wheel zooms in on what is under the pointer. Ctrl+wheel, or the **Height** slider, draws the values flatter or taller. **Reset view** puts turn, tilt, zoom and height back. Each map remembers its 3D view for as long as the program is open. With **Edit point**, drag a point up or down and release to apply. **Shape selection** reshapes a selected area; press **Apply shape** to keep it.

## Checkpoint, Properties and undo

**Checkpoint** > **Set checkpoint** remembers the whole map. **Restore checkpoint** brings it back. A checkpoint is temporary and is not saved with the project.

**Properties…** (Alt+Enter) opens the map's definition.

Ctrl+Z and Ctrl+Y use the same undo history as the hex view.

## Several maps in one window

Maps with the same rows and columns, such as the copies of one map for each gear or cylinder, can be shown side by side. Select them in the map list, right-click and choose **Open side by side**. In the window of a map that belongs to a bank group, press **Group side by side**. Up to 8 maps fit.

The cursor and the selection stand on the same cells in every map. The status line shows the value in each map, with the smallest and the largest. **Mark where they differ** tints the cells that are not the same everywhere. A typed value changes only the map the cursor is in. Click a map, or press Ctrl+Left or Ctrl+Right, to move to it.

A joined table shows maps that the ECU stores in separate blocks as one table. A line marks where one part ends and the next begins, and the status line names the part and the address of the cursor cell. Typing, steps, restore, copy, paste, **Interpolate** and **Smooth** work across that line, each as one undo step. A paste takes values only: change breakpoints in each part's own window. The joined table is read-only when one part is locked, lies in a read-only pack or is kept in step with a bank group, and it says which part is the reason. To make a join, see [Finding and defining maps](maps.md).

## Keep in step

When a map belongs to a bank group ticked **Keep in step**, an edit of its cells is first listed for every member of the group. Accept it and it is written to all of them as one undo step. If one member cannot take the edit, nothing is written and the reason is shown.

## Read-only maps and refusals

- A map from a read-only pack shows **Source map · Read-only**. Use **Map properties…** to save your own copy.
- A map ticked read-only in **Properties** says "Read-only: edits are refused here."
- A change past the map's bounds is refused, and nothing is changed.
- A cell edit that would alter another map's breakpoints is blocked.
