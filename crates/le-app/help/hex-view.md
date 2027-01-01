# The hex view

The hex view shows every byte of the file as cells, with the address of each row on the left. This page covers reading it, moving about, selecting, editing, copying, and the 2D view above it.

## What is on screen

The **Hex view** tab has the groups **Hex zoom**, **2D zoom**, **Cell width**, **Number**, **Show**, **Layout**, **Selection**, **Panes**, **Shading** and **Reference**. A toolbar under the cells holds the editing, map, difference and note commands. **Undo**, **Redo**, **Copy** and **Paste** are on the title bar.

A changed cell takes the changed colour and an underline. Hold the pointer over it to see what it was, what it is now and the change. Map cells are shaded, with the map's name above the row. Notes show as a line over their cells.

## Moving about

| What | How |
|---|---|
| Move the cursor | {fixed:Move the cursor; with Shift, select} |
| Scroll without moving the cursor | {fixed:Scroll one row} |
| Jump 8000h bytes | {fixed:Move by a block} |
| Start or end of the file | {fixed:Start, end of the file} |
| Earlier positions | {fixed:Back, forward} |
| Next or previous map | {fixed:Next map}, {fixed:Previous map} |
| Next or previous note | {fixed:Next note}, {fixed:Previous note} |
| Go to the address held in the cursor cell | {fixed:Follow the pointer under the cursor} |

Bookmarks are numbered 0 to 9. {fixed:Set or clear a numbered bookmark} sets one at the cursor, or clears it when it is already there. {fixed:Go to a numbered bookmark} goes to it.

You can also set any number of bookmarks with a label.

| What | How |
|---|---|
| Set or clear a bookmark at the cursor | {fixed:Set or clear a bookmark at the cursor} |
| Next or previous bookmark | {fixed:Next bookmark}, {fixed:Previous bookmark} |
| The **Bookmarks** list | {fixed:Bookmarks list} |

In the **Bookmarks** list you can go to a bookmark, rename it, delete it, or add one at the cursor with a label. A bookmark shows as a violet flag on its cell and a violet mark on the bar at the right edge. Bookmarks are saved with the project. In a file opened without a project they last until you close it.

A table often does not start on a row boundary. Press {key:origin-here} to start the rows at the cursor, or use {fixed:Move where rows start}. A button **Rows start at** then appears in **Layout**; click it to reset.

For **Go to** and **Find**, see [Search](search.md).

## Cell format

- **Cell width**: **8-bit**, **16-bit**, **32-bit** or **Float**. {key:next-width} steps through them.
- **Number**: the byte order switch reads **HiLo** (Motorola, high byte first) or **LoHi** (Intel); {key:swap-byte-order} swaps it. **Signed** shows values below zero. **Hex**, **Decimal** and **Binary** set the number base.
- **View properties…** ({key:view-properties}) sets **Factor**, **Offset**, **Decimals** and **Unit**. Decimal values show the stored number times the factor, plus the offset. Hex and binary show the stored number.
- **Show**: **Current** or **Original** ({key:show-original}), **Difference** ({key:show-difference}) and **Difference %** ({key:show-percent}).
- For a quick look, hold {key:peek-original} to see the original values, or {key:peek-difference} to see the difference. Let go and the view is as it was.
- **Reference** > **Pause reference** ({key:pause-reference}) hides all difference colours and difference views for a moment. Use it again to bring the same reference back. While it is paused, the status bar and the toolbar say so.

**Layout** sets the columns, from 1 to 64. {key:more-columns} and {key:fewer-columns} change the count and {key:default-layout} returns to 16. You can also drag the line to the right of the cells. **Text**, **Bars** or **Nothing** chooses what shows right of the cells. Ctrl+wheel zooms.

## Selecting

Drag to select. Shift+click extends from the cursor. Ctrl+drag adds another block. Click or drag in the address column to select whole rows. Esc clears the selection.

**Selection** has four modes, and {key:selection-mode} steps through them:

- **Consecutive**: every cell from one corner to the other.
- **Rectangle**: a block of rows and columns, for a table inside wider rows.
- **Rows**: whole rows.
- **Columns**: whole columns.

**Select changes** ({key:select-changes}) selects the changed cells. Use it again for only the increased cells, then only the decreased. {key:add-cell} adds the cursor's cell, {key:select-screen} selects the rows on screen and {key:restore-selection} brings back the last selection. **Save…** and **Load…** keep a selection in an `.ltsel` file.

The status bar shows the count, the range, and the minimum, maximum, mean and sum of the selection.

## Editing

You can type over bytes only in 8-bit hex, showing current values, not signed, with no factor or offset in use. Press Enter or click **Edit bytes**, type hex digits, and press Enter to leave. Each byte is one undo step. In any other format, Enter opens **Change values**.

**Change values** (toolbar **Change**, {key:change-set}) acts on the selection, or on the cursor cell when nothing is selected. Its tabs are **Set**, **Add**, **Percent**, **Round**, **Limit** and **Shift**. It shows what will change before you click **Apply**.

- {key:step-up} and {key:step-down} step values by the small step; {key:step-up-large} and {key:step-down-large} by the large step. Shift+wheel also steps by the small step. Set the sizes under **Step sizes** on the **Editing** page of the settings. **Help** tab > **Settings** > **Preferences…** takes you to the settings.
- {key:interpolate} fills the selection from the cells just outside it.
- {key:undo} and {key:redo} have no limit. To go back many steps at once, see **History** below.
- {key:repeat} does the last change again on what is selected now. It repeats steps, restores, interpolation and **Change values** operations. It does not repeat typed bytes or a paste.
- Right-click > **Restore Original** ({key:restore-original}) puts the original values back. **Restore reference** ({key:restore-reference}) needs a comparison reference.

Cells of an advanced map that is protected in the map list cannot be edited here.

## Copy and paste

| What | How |
|---|---|
| Values as shown, keeping rows and columns | {fixed:Copy as tab-separated values} |
| Bytes, sixteen to a line | {fixed:Copy as hex} |
| A C array, typed to match the cell format | {fixed:Copy as a C array} |

All three are also under right-click > **Copy as**. The same menu has **Copy address** and **Copy value**.

{fixed:Paste, with a preview} opens **Paste**. **Read as** is guessed from the text. For tab-separated values, **How** offers **Replace**, **Add**, **Percent**, **Add to Original**, **Only where higher** and **Only where lower**. **Apply** is one undo step. A block that does not fit from the cursor to the end of the row is refused.

## Maps, notes and addresses

Click a map's cells to pick it in the map list; the hex view takes the map's cell width and byte order. Double-click to open its window. Alt-drag a map whose cells are exactly the selection to move its definition; the bytes stay where they are. To define maps, see [Finding and defining maps](maps.md).

{fixed:Add or edit a note} writes a note at the cursor or over the selection. {fixed:Notes list} opens **Notes**.

{fixed:Logical addresses or file offsets} switches the address column between the addresses the processor uses and offsets in the file. The toolbar button **Logical addresses** does the same.

## Overview

The bar at the right edge is the scrollbar and a small map of the file. It marks changes down its left edge, find hits down its right edge, and maps and notes just inside them. Shift+click on it goes to the nearest difference.

**Panes** > **Overview** opens the **Overview** window: the whole file as a picture, coloured by what is where, with a legend. A frame shows what the hex view has on screen. Click in the picture to go there.

## Split view

**Panes** > **Split view** shows the file twice, one pane above the other. Use it to see two places at once, or the same place in two layouts, such as 8-bit hex above and 16-bit decimal below.

- Each pane keeps its own position, cursor, selection and cell format.
- Both panes show the same file, so an edit shows in both, and undo is shared.
- Click a pane to make it the active one, or press {key:other-pane}. **Panes** > **Other pane** does the same. The ribbon and the keys act on the active pane.
- Drag the bar between the panes to resize them. **Close** on that bar goes back to one view and keeps the active pane's view.

The split is not saved with the project.

## The data inspector

**Panes** > **Data inspector** opens a panel that reads the bytes at the cursor as every integer and float type, in both byte orders, and as binary and text. Where the original differs, it shows the original reading too. Click a value to copy it.

## History

**Panes** > **History** opens the **History** window. It lists every undo step with what it changed, where and when, and marks the step the file is at. Click a step to go back or forward to it in one move. Undone steps stay listed in grey until you make a new edit.

In a project opened from the Workspace, the tab **Map definitions** lists the changes to map definitions, which every open version of the project shares.

## Preview and print

To see selected bytes as a table and graphs without defining a map, right-click the selection and choose **Preview selection**. See [Finding and defining maps](maps.md).

**Project** tab > **Review** > **Print hex view…** prints the rows in view or the selection, or saves them as a PDF. See [Exports and reports](exports.md).

## Shading and hidden rows

**Shading** has **Fade program code**, **Value shading** and **Show checksum coverage**; for the last, see [Checksums](checksums.md).

The toolbar button **Only rows with differences** hides unchanged rows; **Show all rows** brings them back. For two files side by side, see [Compare and import of changes](compare.md).

## The 2D view

**Panes** > **2D view** ({key:plot}) shows the values as a line above the hex view. Click or drag in it to move the cursor and selection. The wheel pans, Ctrl+wheel zooms and a double-click on a map opens it. **Fit values** scales it to the values in view.

## The status bar

The status bar shows the cursor's file offset, its value in hex and as shown, the selection figures and the number of changed bytes. While you type bytes it shows **EDIT (Enter to leave)**.
