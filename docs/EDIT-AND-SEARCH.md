# Editing and searching

## Restore a selection

In the hex grid or map table, right-click the selection to choose the source.

| Action | Shortcut | Bytes used |
| --- | --- | --- |
| Restore Original | F11 | The version marked Original, or the opening bytes for a standalone file |
| Restore reference | Shift+F11 | The selected comparison reference, including any alignment offset |

For example, if Original holds 80, the reference holds 90 and the current value is 100, F11 writes 80 and Shift+F11 writes 90. Choosing **None** as the reference disables the second command. A map restore preserves other fields sharing the same word. For the entire map, use **More → Restore map** or **Restore map from reference**.

## Find and replace

- In **Find**, choose **anywhere** for raw bytes. **Only inside maps** includes the value bytes of enabled definitions, skipping stride gaps. A pattern must fit within covered bytes. **Only outside maps** includes padding between values.
- Under **only inside maps**, combine shape filters with **Open maps only** and **Changed from Original** or **Unchanged from Original**. A changed axis can qualify a map. The search still covers its value cells.
- Choose **every element** to search the project's memories with their own maps and program-code classification. Expand a memory's result count and click an address to open it. Switching memory keeps draft edits, closes the current map windows and comparison, and starts a fresh undo history. Selection filters apply to one memory. Replacement applies only to the current memory.
- To reuse a masked search, try hexadecimal **A?** and replacement **B?** in 8-bit mode. This changes the high nibble while retaining the low nibble. Expand **Saved searches**, enter a unique name and choose **Save search**. Click a saved search to restore the query, replacement, data interpretation, range and filters without writing bytes. Selection and open-map filters use the current window.
- To match either complete byte sequence in 8-bit hexadecimal mode, enter `"AA 11"/"11 AA"`. Both patterns must have the same length. In contrast, `AA/11 11/AA` chooses either value in each position independently. Saved searches preserve the expression.
- Replacement counts cover the current memory. For overlapping hits the earliest match takes precedence. Unchanged replacements are skipped. When the 200,000-hit list fills, the editor counts omitted hits separately. **Replace listed hits only** applies the displayed non-overlapping changes in one undo step. Narrow the search range to work on the remaining addresses.
- Review hits before replacing. Byte edits or scope changes invalidate old hits. With live search off, press Enter to search again. Searching Original is read-only.

A saved selection is tied to its cell width. Choose the matching width and alignment before loading it. If a range is incompatible, the current selection stays in place.

### Search every version or every open window

**Search across** in the Find window sets how far a search reaches. Choose the scope, type the pattern and press Enter or **Search**.

- **Every version of this project** reads the memory on screen in each saved version. Edits you have not saved as a version are left out. Hits are grouped by version. Open a hit to open that version at the address.
- **Every open window** reads the memory shown in each open editor, with its unsaved edits. Open a hit to bring that window to the front at the address. If the window was edited after the search, the status line says so, because the hit may have changed.

Both scopes use the cell width, byte order, range and map filters of the window you search from, and each version or window is judged by its own bytes. Together the images share the limit of 200,000 hits, and the result says when it is reached. These scopes are read-only: replace, markers and selecting all hits work in one window only.

### Search library

Saved searches are kept for this editor profile and shared by its windows: a search saved in one window appears in the others within about a second. Give a search a **Folder**, such as `Boost/Limits`, and a **Note** that says what it finds or when to use it. The list shows the folders as a tree. Rest the pointer on a search to see its pattern, replacement and note. To change the folder or note later, load the search, edit the fields and choose **Update folder and note**. **Filter saved searches** looks in names, folders, notes, patterns and replacements. Searches saved or exported by LlandowEditor 0.0.11, some without a folder or note, are read as they are.

**Export** writes the whole library, or one folder with the folders inside it, to a JSON file. **Import…** reads such a file and lists the names you already use. **Skip** leaves your search as it is and drops the imported one. **Keep both** adds the imported one under a numbered name. Your own searches are never replaced, and a file with an invalid entry is refused whole.

## List the text in a file

Choose **Text strings** (Aa) below the hex view, or **Hex view: Text strings** in the command palette. The window lists every run of readable ASCII text in the memory on screen with its address, length and text, such as part and software numbers. **At least** sets the shortest run, from 4 to 64 characters. The editor remembers it, and 5 is the default. **Filter** keeps the strings that contain what you type, in either case.

Click a string to go to its address and select its bytes. In 16-bit and 32-bit views the selection covers the whole cells around the text. **Copy** copies the text of the chosen string. The list follows your edits. It stops at 100,000 strings and says so. Raise the shortest length to see the rest.
## Read the hex view

- **Fade program code** draws the values in likely program code paler, so tables stand out while you scroll. It is on by default. Switch it on the **Hex view** tab under **Shading**, in **View properties**, or from the command palette. Program code is a guess about each 256-byte block, the same one that colours the overview bar, so a table can be faded and code can be left alone. Changed, selected, found, noted and mapped cells keep their colours.
- **Only rows with differences** hides every row that matches the Original, or the comparison reference when one is set. Choose it in the toolbar under the hex view, in **Differences** or from the command palette. The status line gives the number of rows. Rows you change later are added. A row you restore stays until you choose the command again. **Show all rows**, in the same places and in **Find**, brings the others back. As with Find's **View filter**, a paste that would change hidden rows is refused and synchronised scrolling pauses.
- **Value shading** tints each cell from blue for the smallest value on screen to red for the largest. Smooth tables show as even gradients. It is off by default and is beside **Fade program code**. The scale follows the cell width, sign, byte order and factor, and changes as you scroll. A few extreme cells on screen flatten the rest. The difference views are tinted by the current values. Tinted cells are not faded, and 00 and FF are not drawn pale there. A changed cell keeps a fainter tint, so that its own colour stays easy to read. A comparison has no value shading: the compare window and a hex view linked to another one colour their cells by the difference instead.
- **Show checksum coverage** shades the bytes that the memory's checksum blocks cover and outlines the places where the checksums are stored. The overview bar gets a thin strip along covered ranges, wider at the storage places. A file opened without a project has no checksum blocks, so it has nothing to show. It is off by default. Switch it beside **Fade program code** or in the **Checksums** window. A cell is shaded when any of its bytes is covered. With **Value shading** on, a line under the cell shows it instead. A block whose method is not installed has no outline, because its storage size is unknown. Coverage is shown in the editor's own hex view, not in the compare window. This is for display only: verification, correction and export work as before. Change the colour under **Preferences → Colours**.
- A selection has an outline round its outer edge, so it shows over map colours, value shading and comparison colours. The cursor has a box of its own, which takes the edit colour in edit mode. In a linked view the other side's selection has a thinner outline.

## See what is selected in a map

In a map window's table the selected cells take the **Selection** colour from **Preferences → Colours**, with an outline round the whole block. A cell coloured by its value, its change or its value table keeps that colour as a strip at its right, inside the outline. A changed cell also keeps its underline, with every choice of cell colours. When several cells are selected, the cursor's cell has a second box inside the outline. The outline is grey while another window has the keyboard. The 2D and 3D views mark the selected cells with dots and the cursor with a larger one. With more than 1000 cells to mark besides the cursor's row or column, they leave those dots out, so that the graph stays readable.

## Repair cells from unselected neighbours

Choose **Interpolate** in a map. Existing horizontal, vertical and two-direction commands keep their selected anchors. For repair, select just the damaged cells and use **Linear along X** or **Linear along Y**. With 10, 99, 30 at equally spaced positions, selecting 99 produces 20 and leaves both neighbours alone.

Linear repair needs a neighbour on each side. **Cubic** needs two on each side. **Extrapolate edge** extends a line from two unselected neighbours when the selection touches the edge. These methods use physical axis spacing and require strictly increasing or decreasing finite breakpoints. Review any clipping warning.

## Smooth a selection

**Smooth** or S moves each selected cell to the weighted mean of itself and its neighbours. Click the arrow beside the **Smooth** button to set options for the button. **Strength** blends between the current value (0 %) and the smoothed one (100 %). **Along rows only** and **Along columns only** ignore the neighbours in the other direction. **Keep edge cells** leaves the outer cells of the selection as they are. The options apply to every map window and last until you close the editor. S always smooths at 100 % in both directions.

## Fill a selection

1. Choose **More → Fill selection…** in a table or curve.
2. Enter a formula such as `X + Y` or `current + (original - current) / 2`. X and Y are the displayed axis values. `row` and `col` start at 1 in the map. `original` follows the marked Original.
3. Alternatively, choose **Weighted corners**. Enter four adjustments in displayed corner order. Blank fields contribute zero. Weights follow physical axis spacing. Use **Percent** for percentage changes and **From Original** to adjust the marked values. A single row uses the top adjustments and a single column uses the left ones.
4. Choose **Preview fill** and review the inputs, requested values and rounded results. Invalid numbers or bounds violations block the fill. Clipped values require explicit acceptance. **Apply fill** creates one undo step and preserves unrelated packed fields. Preview again after changing the target or inputs.

## Work out a scale from examples

Open **Properties → Tools → Factor and offset from examples** when you know what some stored numbers should show. Type each stored number and its value. Two pairs give exactly the line through them. With more, the calculator uses the line that comes closest to them all (least squares). Each pair shows what the line makes of it and the error, and the largest error is named below. A large error usually means a mistyped pair or a scale that is not a straight line. Choose **Apply factor and offset**, then review the definition before saving it. Pairs that all have the same stored number are refused.

## Fit a reciprocal scale

Open **Properties → Tools → Reciprocal from three points**. Enter three pairs of stored and displayed values. The calculator fits `value = factor / (stored + leading offset) + offset`. For example, enter 0 → 55, 2 → 30 and 8 → 15, then test 18. The result should be 10 with an inverse of 18. Choose **Use reciprocal scale** and review the definition before saving it.

Stored values must be distinct. Displayed values must rise or fall consistently when ordered by stored value. Straight lines, poles within the examples and unstable fits are rejected. Use the two-point calculator for a linear scale.
