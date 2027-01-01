# Search

This page covers every way to find something: an address, a map, a note, bytes or values, readable text, a command, a project, or a saved version anywhere in your projects.

## Go to

Press {key:goto} or choose **Go to** under the hex view. Type in the box and press Enter.

| You type | Where it goes |
|---|---|
| `1A2B`, `0x1A2B`, `$1A2B` or `1A2Bh` | That hex offset |
| `+100` or `-100` | That many bytes from the cursor, in hex |
| `@80001234` or `L 80001234` | A logical address |
| `F 1234` | A file offset |
| A map name | The map with that name, or the only map that contains the text |
| Words from a note | The note whose title holds every word |

**Go to** accepts map names and note text as well as addresses. From two characters on, matching maps and notes are listed under the box. Click one to go there. Type `map:` or `note:` first to search only maps or only notes. Use `map:` for a map whose name reads as a hex number.

While the address column shows logical addresses, a plain number is a logical address. {fixed:Logical addresses or file offsets} switches the column.

The window also lists **Recent positions**, the last 16 places you jumped from, and **Bookmarks**. {fixed:Set or clear a numbered bookmark} marks the cursor and {fixed:Go to a numbered bookmark} returns to it. For bookmarks with a label, see [The hex view](hex-view.md).

## Find

Press {key:find} or choose **Find** under the hex view. The window has five tabs.

- **Hexadecimal**: one value for each cell.
- **Decimal**: values as the hex view shows them, with factor and offset.
- **ASCII**: the characters you type.
- **Difference**: cells changed up, down or either way, by at least an amount.
- **Map list**: maps by name, symbol, description, folder or address.

On the **Hexadecimal** tab, separate the cells with spaces.

| Pattern | Finds |
|---|---|
| `3F` | That value |
| `??` or `?` | Any cell |
| `?F` or `1?3?` | Any hex digit in place of the question mark |
| `11/22/33` | Any of these values |
| `"AA 11"/"11 AA"` | Either whole sequence |
| `>10`, `<20` or `>10<20` | Above, below or between |

### Options

- **Maximum difference** also finds values a little below or above the one typed.
- **Strictly monotonic** finds runs of rising or falling values, mostly axes.
- **In maps** limits the search to **only inside maps**, **only outside maps** or **only inside chosen maps**. For the last, tick the maps in the list that appears. Its filter box works as **Search maps** does, and **Tick all shown** ticks every map the filter leaves.
- **Range** takes two hex addresses. **Presets** fills them in for the whole file, the selection, the visible area or any map.
- **Look in** searches **the selection only**, or **the original**, which is never changed.
- **Elements** appears in a project with several memories. Choose **every element** to search them all.

### Results

At most 200,000 hits are kept. {key:find-next} and {key:find-previous} step through the hits, also after the window is closed.

Under **Result as**, **Selection** selects every hit, **View filter** shows only the rows that hold a hit, and **Markers** puts a marker on every hit.

To search for the cells you have selected, press {key:find-selection}. It takes at most 64 cells.

### Replace

Type the new values in **Replace with**. **Replace** changes the hit under the cursor and goes to the next. **Replace all** changes every hit in this memory that does not overlap another, as one undo step. A replacement in chosen or open maps says how many cells in how many maps it changed.

### Search across

- **this window** is the normal search.
- **every version of this project** reads this memory in each saved version. Edits not saved as a version are left out.
- **every open window** reads each open editor, with its unsaved edits.

For the last two, choose **Search**, then open a hit to go to that version or window. Replace works in one window only.

### Saved searches

Open **Saved searches** in the Find window, type a **Search name** and choose **Save search**. A saved search keeps the mode, scope, range, filters and replacement.

## Text strings

Choose **Text strings** under the hex view. It lists every run of readable text. **At least** sets the shortest run and **Filter** narrows the list. Click a string to select its bytes.

## Command palette

Press {key:palette} and type part of a command's name. Press Enter to run the command.

## Maps and projects

The map list has its own **Search maps** box. In it, `id:` searches only the map ID and `name:` only the name. See [Finding and defining maps](maps.md).

On the **Projects** page, the search box filters the project list by name, plate, make, engine or ECU.

## Search versions and batch export

On the **Projects** page, choose **Search versions…**. It searches the saved versions of every project in the filtered list. Choose a mode, then **Search saved versions**.

- **Saved versions** lists them all.
- **Maps** finds maps by name, symbol or ID, by value range or unit, or those changed from the Original.
- **Hex bytes** finds a byte pattern such as `1F ?? 03`.
- **Duplicates** groups identical saved images.
- **Similar images** finds projects by equal bytes at the same offsets as a reference. Select the reference project and version in **Projects** before you open the window. The best matches come first.

**Duplicates** and **Similar images** do not open every project. The editor fingerprints the saved images of your projects folder in the background, after the project list refreshes. Until that first pass has finished, the search window says that the results may be incomplete. Search again when it has finished.

Each result row has **Compare with this**, **Use as donor** and **Open match**. After a **Maps** or **Hex bytes** search, **Open match** also opens **Saved search matches**, where **Previous match** and **Next match** step through the places found. **Use as donor** needs an open editor. See [Compare and import of changes](compare.md). For batch export, see [Exports and reports](exports.md).
