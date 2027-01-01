# Finding and defining maps

This page covers the **Maps** side panel, defining a map by hand, map sets, importing a map list, finding maps with a detector, and the tools for working through many maps. Editing values is in [The map window and editing](map-window.md).

## The Maps panel

The panel lists **Project maps** (your own editable map sets), one section for each map provider, **Imported maps** and **Saved DTC table**.

- Click a map to select its bytes in the hex view. Double-click it to open it.
- Ctrl+click or Shift+click selects several maps.
- Drag a map onto a pack or folder to move it. Hold Ctrl as you drop to copy it.
- Marks on a row: a star for a favourite, **A** for advanced, **!** for a potential map, a dot for changed values and a small mark for a flag.
- Right-click a map for **Open**, **Map properties…**, **Pin to favourites**, **Mark as advanced**, **Duplicate**, **Copy to next address**, **Create several maps…** and **Delete map…**. The same menu has **Flag**, **Export values as CSV…**, which saves the values with their axes, name and unit, and **Create rule from this map…**.

In the [hex view](hex-view.md), {fixed:Next map} and {fixed:Previous map} step through the maps.

## Search, filters and views

Type in **Search maps**. Every word must match.

| You type | It finds |
|---|---|
| a word | maps with it in the name, ID, description, unit, folder or address |
| `-word` | maps without that word |
| `16x12` | maps of that size, columns by rows |
| `0x1A2B` or `$1A2B` | maps that contain that address |
| `value`, `curve` or `table` | maps of that shape |
| `folder:name` | maps in that folder |
| `id:text` | maps with that text in the map ID only |
| `name:text` | maps with that text in the name only |

**Filters** narrows the list by content, changes, comments, shape, duplicates, potential maps and flags. **Reset** shows every map again.

**Map view** offers **All**, **Favourites** and **Simple**, **View by folders** or **View by item type**, **Show IDs** and **Protect advanced maps**. **Simple** hides the maps you marked as advanced. **Protect advanced maps** blocks edits to them and their axes.

## Item summary

**Maps** tab > **Maps** > **Item summary** shows every map in one table. The columns are **Item name**, **Type**, **Location**, **Hex** and **Calculated**. The table follows the search, the filters and the packs that are switched on. Click a row to jump to the map in the hex view. Double-click to open it. Click a column heading to sort by it. A second click reverses the order and a third puts it back. The **Maps** tab of the Map manager sorts in the same way.

## The Maps tab

The **Maps** tab has three groups. **Maps** holds **Define map**, **Preview selection**, **Item summary**, **Patches** and **Map manager**. **Data** holds **Analyser** and **Data logs…**. **Import** holds **Find maps**, **Structural scan…**, **Import map list…**, **Maps from similar projects…** and **Definitions for this file…**.

## Preview a selection

Not sure whether some bytes are a map? Select them in the hex view and choose **Maps** tab > **Maps** > **Preview selection**. The window shows them as a table, a 2D graph, a 3D surface or slices. Change the value width, the byte order, **Signed** and **Columns**, and the views redraw. Nothing is written by looking. **Define as map** opens the new-map form with this shape.

## Defining a map

1. Select the map's cells in the hex view.
2. Press {key:define-map}, or choose **Maps** tab > **Maps** > **Define map**. The project must be writable.
3. The **Define map** window takes the size from the selection and the data type, factor and unit from the hex view. Correct them.
4. Press **Create**.

The **Map** tab holds **Name**, **Unit**, **ID**, **Folder**, **Start address**, **Columns × rows**, **Data** and the conversion. The **X axis** and **Y axis** tabs set the **Breakpoints**: **Counted**, **Typed in**, **From memory** or **Inside the map**.

Tick **Then select the space after it** to define the next map straight away. A map that runs past the end of the file is refused, and so is an axis factor of 0.

## Moving and deleting

Right-click a map's bytes in the hex view and choose **Drag map**. Click where it should go, or Ctrl-click to duplicate it there. You can also select exactly the map's cells and Alt-drag them. **Drag start** and **Drag end** change where the map begins and ends. A map that would run off the file is left as it was.

**Create several maps…** makes a run of maps with the same layout at a spacing you give in hex.

**Delete map…** removes the definition only. The file bytes stay unchanged, and {key:undo} brings the definition back.

## Map sets and the Map manager

The + button at the top of the panel > **New map set** makes an editable set. Imported and detected packs are marked **Read only**. To change one of their maps, open **Map properties…**. Saving hides the original and stores your copy in the set chosen under **Save to**.

**Maps** tab > **Maps** > **Map manager** has the tabs **Maps**, **Languages**, **Value tables**, **Symbols**, **Fault tables** and **Definition**.

To keep map names in a second language, set **Written in** under **Pack details**. Then open **Languages** and choose the language. **Translate missing online** fills the gaps and needs a sign-in. Nothing is stored in the pack until you save. **Show in this language** switches the pack over.

## Importing a map list

Choose **Maps** tab > **Import** > **Import map list…**. An `.ltdef` file is read on this computer. Other file types need a converter from a plugin or extension. In the review window, where it asks, tick **I reviewed the placement and conversion report**, then press **Import**. The maps arrive as a read-only pack under **Imported maps**.

## Finding maps

**Find maps** runs detectors that a plugin or extension supplies; see [Extensions, plugins and online services](extensions.md). Without one the button is greyed. Its tip says: "Online providers receive the full working image."

Nothing is added until you press **Sync map packs**. Found maps start as potential maps. Press {key:potential-next} and {key:potential-previous} to go through them. Right-click one and choose **Confirm** or **Dismiss**. A dismissed map is not proposed again.

**Structural scan…** searches a selected range or at the cursor with a detector that supports it. Under **Detector**, each one says **Local** or **Online**. Select the bytes in the hex view first, fill in the detector's values and press **Scan**. What it finds is added to that detector's map pack, and maps found elsewhere stay.

The plugin SDK comes with an example detector, **Map finder**. It looks for tables and curves that are stored together with their own sizes and axes. What it finds are potential maps for you to review: each has its axes, a confidence figure and a name that says only its shape and address. It does not guess names, units or scaling.

In a potential map's window, **Confirm and next** and **Dismiss and next** settle the map and show the next potential one straight away.

## Maps from projects and files you already have

After you make a project, the editor looks through your projects folder for projects made from the same file, or a nearly identical one, that already have maps. If it finds any, a quiet bar offers them. **Maps** tab > **Import** > **Maps from similar projects…** shows the same list at any time, with how equal each file is and how many maps it has. Choosing a project opens the usual import review. Nothing is added until you accept it, and the other project is never changed. To stop the automatic look, open the settings, choose **Projects folder** and untick **Offer the maps of similar projects after a project is made**.

You can also keep your own definition files (`.ltdef`) in one folder. Set it in the settings under **Projects folder** > **Definitions folder**. When you make or open a project that has no maps, the editor offers any definition made for exactly that file, or for the same ECU software number and file length. **Definitions for this file…** does the same at any time. The folder is only read.

Both happen on this computer. Nothing is sent.

## Flags

Flag a map **To check** or **Done** while you work through a file.

- In the map list, right-click a map, or several selected maps, and open **Flag**.
- Press {key:flag-to-check} or {key:flag-done} for the map picked in the list. Press the same key again to take the flag off.
- A map's own window has the same choice.

The list shows a count such as "12 to check, 30 done". Click it to show only the maps still to check. **Filters** > **Flags** offers **To check only** and **Not done**. Flags are saved in the project, so they travel with it.

## Naming rules and learned axes

A naming rule gives potential maps of a known size, value range and axis the name and scaling of a map you know.

1. Right-click a map you have finished and choose **Create rule from this map…**.
2. Right-click a pack and choose **Rules and learned axes** > **Apply naming rules…**. Or select potential maps and choose **Apply naming rules…**.
3. The preview shows what each map would be called. Tick the names you want and apply. It is one undo step.

A map that fits two rules is left alone, and nothing is marked as confirmed. **List of rules…** renames, edits, deletes, exports and imports rules.

**Learn axes from this project** remembers how your confirmed maps describe their axes. **Apply learned axes…** then offers the same description for undescribed axes with identical breakpoints, with a preview. **List of learned axes…** shows what was learned.

Rules and learned axes are kept on this computer, not in the project.

## Maps that belong together

Select two or more maps in the map list to see these commands.

- Right-click one of them and choose **Open side by side** to show maps with the same rows and columns in one window. See [The map window and editing](map-window.md).
- **Join as one table…** joins maps that the ECU stores in separate blocks. Put the parts in order and choose whether they lie below each other, side by side, or are the high and low bytes of one number. The dialog shows the joined size and first values, or says why the maps do not fit. **Joined maps…** lists the joins saved with the project, to open, rename or forget. A joined table is a view: its parts stay separate maps in lists, comparison and export.
- **Bank groups…** saves maps that should hold the same values. Tick **Keep in step** on a group, and an edit of one member's cells in its map window is listed for every member first and written to all of them as one undo step. If one member cannot take the edit, nothing is written and the reason is shown. Edits made any other way are not copied, and the group then shows as differing.

## Follow cursor

On the status bar, open **Follow cursor** and tick **Follow cursor in editable map**. The map under the cursor then opens as you move. **Pin this map** keeps it open.
