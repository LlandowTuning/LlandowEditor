# Map surfaces and linked lookups

## Inspect and edit a surface

Open a map with at least two rows and two columns and select **3D**. **Index** gives each adjacent pair the same spacing. **Physical** uses each axis’s displayed breakpoints. For example, on an axis with 0, 10 and 100 the middle vertex lies one tenth of the way across. A decreasing axis keeps its displayed order. An axis with missing, repeated or unordered values falls back to index spacing with a warning.

The mesh, cursor, ticks, picking and measurement overlay use the same projection. Each dimension is normalized separately. Large maps draw a sample of vertices, including the cursor. Select a cell in the table to expose its vertex if it was omitted. Comparison lines identify the active display baseline or comparison side.

- **Rotate** changes the camera. Click a vertex to select it, or Shift-click to extend the selection. Every selected vertex drawn has a dot, unless there are more than 1000, and the cursor has a larger one.
- **Edit point** changes one vertex. Drag vertically to preview the stored value. Release to apply one undoable edit. Escape cancels. The editor refuses clipping, bounds violations, locked maps and edits against stale data.

### Compare the actual grids

2D and physical 3D use a common domain for the current and reference axes. For instance, a peak on a reference grid at X = 10 stays there if the edited grid moves its peak to X = 50. In paired 3D windows, toggle **Physical spacing** to compare positions. In 2D, if a row or column has moved, the annotation identifies the nearest reference slice. Missing or non-finite cells interrupt lines and leave holes in faces. Hover the × marker to inspect a missing value. The marker cannot be dragged into a new value.

### Shape several cells at once

1. Select a rectangle in the table, or click a point in **Rotate** mode and Shift-click the opposite corner.
2. Choose **Shape selection**. Drag **Lift** to adjust the whole area. Drag a corner control to add a local adjustment. The other points follow physical breakpoint spacing. Increase or reduce **Sensitivity** to change the adjustment per pixel. Click a numeric control for exact entry.
3. Review the highlighted stored heights and the maximum absolute boundary slope before and after on each axis. A slope is unavailable when there is no adjacent cell or a neighbouring value is invalid. Clipping, bound violations and writes into another definition’s storage stop the preview.
4. **Apply shape** makes one undoable edit. **Cancel shape** or Escape discards the preview. A changed selection, image, definition or display scale invalidates the proposal.

## Copy and edit without losing precision

Map copy preserves physical values even when display precision hides fractional digits. Copy with axes also retains full breakpoint precision. When pasted text matches the last map copy, the editor checks the units of the included values and axes and stops a mismatch. External spreadsheet text contains no unit metadata.

Copy with axes shows incoming heading differences even if the two values appear identical at display precision. **Paste values only** keeps the destination axes when a spreadsheet contains rounded labels. An unchanged numeric edit preserves signed zero. Use an explicit raw edit to change its bit pattern.

Ctrl-click cells in the table to mark a disconnected set for copying. These marks only affect copying. The existing rectangle is still the edit selection. Ctrl+C copies marked values with an X mask over every intervening cell. **Copy with axes** also includes breakpoints. Escape, a normal cell selection or **Clear copy marks** clears the marks.

Use **More → Copy data…** or the table context menu for spreadsheet reports. Choose **Stored values**, **Measured mean**, **Mean error** or **Sample count**. The last three require the current worksheet from the analyser. Reports include the X, Y and value units, preserve blank positions and are deliberately labelled so they cannot be pasted directly as map values.

Open an editable axis heading to see its full value and the maps using those bytes. Accepting an unchanged value leaves the bytes and undo history alone. A duplicate or out-of-order breakpoint requires explicit acknowledgement and can prevent interpolation.

In **Properties**, memory axes offer **Direct**, **Add deltas** and **Subtract deltas**. Cumulative storage uses integer words and linear scaling. The first word holds an absolute count. In ascending address order, the editor adds or subtracts each subsequent word, then applies the factor and offset. Display reversal happens last. Stride padding remains untouched.

For example, the words 100, 10, 20 in **Add deltas** give 100, 110, 130 at unit scale. Editing the middle point to 115 previews 100, 15, 15. The compensating word keeps the last point at 130. Check the shared users before applying. Undo restores both words together. Paste with axes and resampling use the same encoding rules. The editor rejects changes that cannot fit the delta storage. Packs using this feature require schema 4 and LTDef files declare the cumulativeAxes requirement.

Changed headings indicate physical movement. The accent colour marks compensating storage changes that keep a coordinate fixed. Hover the heading to see its old and new values or the encoding-only notice.

### Paste special

Press Ctrl+Shift+V in a map window, or choose **More → Paste special…**, to preview the pasted values and choose **How** they are combined with the map. **Replace** takes the pasted value and is the default. **Add** adds it to the current value. **Percent** changes the current value by that many percent, so 5 turns 200 into 210. **Add to Original** adds it to the marked Original's value, so pasting twice does not add twice. **Only where higher** and **Only where lower** change just the cells the pasted value would raise or lower. Every mode except Replace leaves the breakpoints alone. Rounding, bounds and the clipping confirmation work as for any other paste, and the paste is one undo step. Percent needs a ratio quantity, like other percentage edits.

The same choice appears whenever a paste opens its preview. In the hex view, choose **How** in the Paste window when the text is read as tab-separated values. Amounts are read in the view's base, percentages always as decimal, and a result that does not fit the cell refuses the paste.

### Replace a breakpoint

The number of rows and columns is fixed in the file, so a breakpoint that adds little can give its slot to a more useful one. Choose **More → Resample…**, open **Rank breakpoints by reconstruction error** and choose **Replace breakpoint…** beside a row or column. Enter the new breakpoint. The editor suggests the middle of the widest gap that remains. The whole map is resampled onto the new axis. Before you apply, the panel shows the old and new values with the largest and mean error, which compare the old values with the new surface at the old breakpoints. A value that is a breakpoint already, or becomes one when stored, is refused. Check the listed maps that share the axis. **Apply** writes the axis and the values as one undo step.

## Keep bank offsets and respect limits

Choose **Bank groups → Review differences… → Apply difference from each bank’s Original**. A source change from 100 to 110 proposes 90 for a bank whose Original was 80. Subsequent applications do not accumulate the change. Review the target checkboxes and any previously edited cells, which start unchecked. A moved axis or named-state definition cannot receive a numeric bank difference.

Percentage edits, multiplication, percentage fills and percentage display require a verified ratio quantity. Use an additive adjustment for °C or °F. Shifting a row checks the bounds of each changed destination. If an invalid value would be propagated, the entire shift is refused.

## Compare original coordinates in a fill

Under **More → Fill selection**, a formula can use X, Y, original_x, original_y, current, original, row and col. Row and column numbers start at 1. The original coordinates use the current definition to decode the marked Original’s bytes. Fixed and indexed axes retain their definition values. Changing the visible reference leaves the formula unchanged. The preview reports unavailable original coordinates.

For example, after moving X from 10 to 15, the formula X - original_x previews 5.

## Trace a map chain

Choose **More → Evaluate map chain** on a confirmed map. Enter the first lookup’s physical inputs, or select **Use visible log point** for the current measurement overlay. Each lookup shows its contributing cells and weights. A one-point axis needs no input.

1. Select **Add lookup** and choose an existing curve or table from an enabled pack for this element.
2. Choose the downstream X or Y axis and enter a calculation using lowercase x for the preceding output. For example, x * 2 turns a result of 25 kPa into 50 kPa.
3. Leave the result unit blank to inherit the preceding output unit. The editor converts compatible units for the receiving axis. If a calculation changes the physical quantity, enter the unit its result represents. Verify the formula and declared unit together.
4. Supply any other required input. Inspect the intermediate result, converted input, interpolated cells and final output. Add another lookup or remove the last step as needed.

A missing input, repeated map, invalid expression, incompatible unit or out-of-range lookup stops the chain at that step. No extrapolation occurs. The panel reads live map values and has no apply action. Closing it discards the temporary chain.
