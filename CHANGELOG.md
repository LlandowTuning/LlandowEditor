# Changelog

All notable changes to LlandowEditor are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/). Work that is not in a release yet is under Unreleased.

## [Unreleased]

## 0.0.14 - 2027-01-02

### Editor

- Standalone alpha packages are available for Windows x64 (MSI), Apple silicon (DMG) and Linux x64 (DEB and AppImage).
- Every symbol and icon now shows on macOS and Linux. Arrows, the gear, ticks, crosses and the Switch icon used to come from a Windows font and could appear as empty boxes elsewhere. The Switch icon is now drawn by the editor and looks the same on every system.
- In the project list, **Batch export**, **Search versions** and **Update projects…** move to a row of their own when the window is too narrow, instead of being drawn over **Columns…** and **Export list**.
- A project imported from a folder of binaries that cannot be finished no longer leaves the empty folders that were made for it.
- **Imported from** in the project details shows the file name also when the project was made on Windows and is opened on macOS or Linux. It used to show the whole path there.

## 0.0.13 - 2027-01-01

### Editor

- Changes can be saved to a file and applied elsewhere. In the **Differences** list, **Save changes as a file…** writes every changed run, or only those inside the selection, with its address, original bytes and new bytes, under a name and a note. **Apply changes from a file…**, in another project or on another computer, shows each run against the open file before anything is written: it fits, is already applied, does not fit, or lies outside the file. Only the ticked runs that fit are written, as one step that `Ctrl+Z` takes back. The file is an ordinary `.ltdef` 1.2 that holds one patch.
- **Split view** (**Hex view → Panes → Split view**) shows the open file twice, one pane above the other, for example 8-bit hex above and 16-bit decimal below. Each pane keeps its own position, cursor, selection and data view; edits and undo are shared. Click a pane or press `F6` (**Other pane**) to make it the active one, drag the bar between the panes to resize them, and press **Close** on that bar to go back to one view. The split is not saved with the project.
- **F1 now opens Help.** LlandowEditor has built-in Help that works without a connection: pages on projects, importing, the hex view, maps, compare, search, checksums, exports, backup, plugins, updates and troubleshooting, with a search across all of them. `F1` opens the page for the window in front, and **Help pages** is on the Help tab. The keyboard shortcut list has moved to `Shift+F1` and is also a button in the Help window. Keys shown in the pages follow the changes you make on the **Keys** page.
- **Pause reference** (`Shift+P`, also on the toolbar and the **Hex view** tab) hides all difference colours and difference views for a moment and then brings the same reference back. `Shift+P` no longer switches the 2D view; plain `P` still does. The first, previous, next and last difference commands can stop only where the file differs from the Original: switch this with **Steps against the Original only** (the **O** button beside the difference arrows). The choice is remembered and the status line says which measure each jump used.
- The editor can check for updates from behind a proxy. In **Preferences → General → Network** choose **Use the system setting**, **No proxy** or one HTTP proxy address such as `http://proxy:8080`. **Test** tries the update site and says what happened. With the default, **Use the system setting**, a computer that has the `HTTPS_PROXY` variable or a Windows proxy server set now sends the update check, its downloads and the reports you chose to send through that proxy; before, they always went directly. HTTPS and SOCKS proxies, proxies that need a sign-in and proxy scripts are not supported. No user name or password is kept.
- Keep a copy of the whole projects folder on another disk or a network share, from the new **Backup** page in Settings. A backup copies only what changed, keeps replaced and deleted files in a history for as long as you choose, and can be checked file by file against the SHA-256 written down when each file was copied. A restore goes into a new folder by default and never replaces a project that is already there. See `docs/BACKUP.md`.
- A project can be saved as one file to send or to keep: **Project → Files → Save as one file…**, or right-click a project in the list. The form says that the file holds the whole project, client and vehicle details and notes included, and lets you leave out linked files and saved versions; your project is not changed. Open a `.ltpack` file by dropping it on the editor, with **Import project… → Project file (.ltpack)…**, or by naming it on the command line. Every file in it is checked first. A file that is damaged, was changed or was saved by a newer LlandowEditor is refused with the reason, and nothing is imported.
- Drop or open a ZIP without unpacking it first. The editor lists what is inside, opens a zipped project as a new copy in your projects folder, and imports binaries and other files one at a time or together. A ZIP that is protected by a password, damaged or unsafe is refused with the reason.
- **Import project… → Folder of binaries…** turns a whole folder of ECU files into projects. The editor shows a plan before it writes anything: which files become one project, which is the Original, which are versions, and why. Change the plan, then press **Start**. Your files are only read, nothing is sent anywhere, and an existing project is never overwritten.
- **Import project… → WinOLS folder…** imports a whole folder of WinOLS projects, subfolders included, into matching folders in your projects folder. The editor shows what would be sent and asks you to confirm your right to send it before anything leaves the computer. Files imported before are skipped.
- A WinOLS import runs in a window that can stay open beside your work, or be closed and brought back. When it ends it lists every file with its result; the list can be copied or saved as a CSV file, and **Retry** sends only the files that failed. Closing the program during an import asks first. A WinOLS project that stores an image of another size than its Original now imports, with that image left out and named.
- **Update projects…** above the project list runs upkeep jobs over many projects in one pass: check that every project opens and its saved versions and linked files are intact, verify checksums on saved versions, refresh the details the list shows, move projects saved by an older version to the current format (the old files are copied into the project's backups folder first), and tidy vehicle fields. **Preview** shows project by project what each job would do; nothing changes until **Start**. Projects that are open, read-only or changed since the preview are skipped with the reason.
- A batch export runs in its own window, with progress and a result for each file. Stop it between files, and copy or save the results when it ends. It goes on if you close the Search versions window.
- **Search versions** finds duplicate saved images without opening any project, and similar images by reading only the closest candidates. The editor fingerprints the saved images of your projects folder in the background. Until that first pass has finished, the search window says that duplicate and similar results may be incomplete.
- After you make a project, the editor looks through your projects for ones made from the same file, or a nearly identical one, that already have maps, and offers them in a quiet bar. **Maps from similar projects…** on the Maps tab shows the same list at any time. Choosing a project opens the usual map import review. It all happens on your computer, and the automatic look can be switched off in **Preferences → Projects folder**.
- Keep your own definition files (`.ltdef`) in a **Definitions folder**, set in **Preferences → Projects folder**. When a project without maps is made or opened, the editor offers a definition made for exactly that file, or for the same ECU software number and file length. **Definitions for this file…** on the Maps tab does the same at any time. The folder is only read.
- Add project fields of your own on the new **Project fields** page of Preferences: text, a number, a date or yes/no. They appear on an **Own fields** tab in Project properties and New project, can be columns of the project list, where they are searched, filtered and sorted like the built-in ones, and are in the list's CSV file.
- **Export list as CSV…** saves the project list as shown, in the current order, with all details. Map values can be saved as CSV with their axes, name and unit, from a map window (**More → Export as CSV…**) or for one or more maps from the map list.
- Print a map, the hex view (the rows in view or a selection) and the change report, or save any of them as a PDF. A printed map looks as its window shows it, with changed cells marked. Where the PDF viewer has no print command, the PDF opens so that you can print it from there.
- Reading in a binary now warns when the file looks like a bad read: nearly all one value, repeated blocks, or signs of a stuck address or data line. The warning shows on the New project form, when a file is imported as a version, and in the Overview window. It is only a warning; some ECUs store two copies on purpose.
- The welcome screen can open a sample project with maps and two versions, so you can try the editor without a file of your own. Its values are made up and are for no vehicle.
- After an update the editor says which version it is now, and **Help → What's new** shows what changed in each released version.
- **Help → What leaves this computer** lists every case in which the editor contacts a server or passes your data to an extension or a plugin, and for each one what is sent, when, and how to switch it off.
- Take your settings to another computer: **Preferences → General → Export settings…** saves preferences, shortcuts and colours to a file, and **Import settings…** shows what such a file would change and asks first. Folders, recent projects, the proxy, reporting choices and your account are never in the file. Your previous settings are kept in a backup file before an import.
- Choose how **Export file** names its file: **Preferences → General → Export file name** takes a template with the placeholders of the batch export (`{project}`, `{version}`, `{element}`, `{hash}`, `{id}`, `{n}`) and shows an example as you type. Unchanged, the suggested name is as before.
- A version can be marked **Finished (locked)** in the Versions window. It shows a padlock and cannot be saved over or deleted, and the project cannot change size, until you choose **Unlock…** and confirm. Editors up to 0.0.12 show the lock as the State text and keep it, but do not enforce it.
- **New version from parts…** in the Versions window builds a version from a base version and a list of part versions. When a part changes the version is marked out of date, and **Rebuild…** makes its image again, using your earlier conflict choices where they still fit. Such a version cannot be edited by hand until you detach it.
- **Compare several…** shows one table of maps across two to eight versions of the open project or of others. Each column says whether a map matches the first side, how many cells differ and by how much. Open a map to see every side's values. The window is read-only.
- The hex view has bookmarks with labels: `Ctrl+F2` sets or clears one at the cursor, `Alt+PageDown` and `Alt+PageUp` step between them, and `Ctrl+Shift+B` opens a list to go to, rename or delete them. A bookmark shows as a violet flag on its cell and a violet mark on the overview bar. Bookmarks are saved with the project; in a file opened without a project they last until it is closed.
- Hold `O` to see the original values, or `C` to see the difference, in the hex view and in a map window; let go and the view is as it was. Both keys can be changed in **Preferences → Keys**.
- A **History** window (**Hex view → Panes → History**) lists every undo step with what it changed, where and when, and marks the step the file is at. Click a step to go back or forward to it in one move. In Workspace the same window can also show the shared history of map-definition changes.
- A **Data inspector** panel (**Hex view → Panes**) shows the bytes at the cursor as every integer and float type in both byte orders, and as binary and text. It shows the original reading where it differs, and a click copies a value.
- **Preview selection** shows the selected bytes of the hex view as a table, a 2D graph, a 3D surface or slices, without defining a map. Change the value width, byte order, sign and number of columns and the views redraw. Nothing is written, and **Define as map** takes the shape to the new-map form.
- Find and replace can be limited to maps you tick in the Find window (**In maps → only inside chosen maps**), with a filter box and **Tick all shown**. A replacement in chosen or open maps says how many cells in how many maps it changed. In **Search maps**, `id:` searches only the map ID and `name:` only the name.
- Map window selections need not be a block: invert the selection (`Ctrl+I`), select every cell whose value lies in a range you type, or select the changed cells. Typing, stepping, restoring and copying then work on exactly the outlined cells. Copy the X or the Y axis as one line, and set a whole axis by typing or pasting a line of breakpoints, with a preview. A single copied number pasted onto several selected cells fills them all. These commands are in the **More** menu, the right-click menu and the command palette under **Map window**.
- A map window can show the map's description and comment under its title: switch it with the **i** button in the header. **Transpose** swaps a map's rows and columns, and Undo puts them back. The status line gives the sum of the selected cells, and cells can be coloured **By percent change from the original**. A potential map's window has **Confirm and next** and **Dismiss and next**.
- In a map's 3D view the wheel zooms in on what is under the pointer. `Ctrl`+wheel, or the **Height** slider, draws the values flatter or taller. **Reset view** puts turn, tilt, zoom and height back. Each map remembers its 3D view while the program is open.
- Maps with the same rows and columns, such as per-gear or per-cylinder copies, open side by side in one window: select them in the map list and choose **Open side by side**, or press **Group side by side** in the window of a map that belongs to a bank group. The cursor and selection stand on the same cells in every map, and **Mark where they differ** tints the cells that are not the same everywhere. Up to 8 maps fit.
- A table that an ECU stores in several blocks can be shown and edited as one. Select two or more maps and choose **Join as one table…**: the parts lie below each other, side by side, or are the high and low bytes of one 16-bit number. Typing, steps, restore, copy, paste, **Interpolate** and **Smooth** work across the line between the parts, each as one undo step. **Joined maps…** lists the joins saved with the project. A joined table is a view: its parts stay separate maps in lists, comparison and export.
- A bank group can be ticked **Keep in step**. An edit of one member's cells in its map window is then listed for every member first and written to all of them as one undo step. If one member cannot take the edit, nothing is written and the reason is shown.
- Flag maps **To check** or **Done** as you work through a file: from the map's window, from the right-click menu of the map list, for several maps at once, or with `Ctrl+Shift+T` and `Ctrl+Shift+D`. The map list shows a count such as "12 to check, 30 done", and its filter can show only the maps still to check or those not done. Flags are saved in the project.
- Make a naming rule from a map you know (**Create rule from this map…**) and apply your rules to potential maps, with a preview and one undo step. A map that fits two rules is left alone, and nothing is marked as confirmed. The editor can also learn how your finished maps describe their axes and offer the same description for undescribed axes with identical breakpoints. Rules and learned axes are kept on your computer, and rules can be exported and imported.
- In the Map manager and the Item summary, click a column heading to sort by it; a second click reverses the order and a third puts it back.
- The colours of a map's cells, from the lowest value to the highest and for raised and lowered cells, can be changed in **Preferences → Colours**. Two ready-made sets, **Red-green** and **Blue-yellow**, suit those kinds of colour blindness: their colours run from dark to light.
- The checksum indicator on the status bar keeps up with your edits. Changing a byte that a checksum block covers, or the stored checksum itself, shows "checksums changed, not checked" at once; about a second after you stop, the blocks are checked again in the background. Edits elsewhere leave the result alone. Point at the indicator to see which blocks are wrong. The automatic check never corrects anything and does not run for blocks that use a plugin's or extension's method. Switch it off with **Check again by itself after an edit** in the Checksums window.
- Checksum profiles: save the blocks you set up for one file under a name and set them up again in the next file of the same ECU, from the **Profiles** menu in the Checksums window. The editor first checks the profile against the open file, says whether it is very likely the right one, and lists any block that does not fit. Applying a profile only sets up blocks; it never changes the file and can be undone in one step. Profiles can be renamed, deleted, exported and imported.
- **Blocks from a table…** in the Checksums window adds blocks from a multipoint table in the file: enter where the table starts, how many entries it has and its base address. A preview shows each block, or why an entry is refused. The blocks start unchecked, and no byte of the file is changed.
- A plugin's map detector can search just the bytes you select: choose **Maps → Structural scan…**, pick the detector, type its values and press **Scan**. The sheet says for each detector whether it runs locally or online. What it finds is added to the detector's map pack without removing maps found elsewhere.
- Opening a cell for editing and pressing Enter, or typing back exactly what the cell shows, no longer changes its bytes. A number typed differently from the shown text is stored exactly.
- Removing the editor on Windows deletes only the editor's own files and keeps anything of yours in its folder, and it refuses while an editor window is open. Shortcuts start in Documents. A download is deleted after installing only if it was in Downloads or on the Desktop. Running a newer download while the editor is open says that the new version starts next time.
- A faint stray line that could cross a map's 3D view is gone.

### Project

- A new example plugin, `map-finder` (`crates/le-ext-sdk/examples/map-finder`), searches a file, or a selected part of it, for tables and curves that are stored together with their own sizes and axes, in 8 bit and in 16 bit of either byte order. Each find is proposed as a potential map for you to review, with its axes, a confidence figure and a name that says only its shape and address, such as "Table 16x12 at 01A2C0". It guesses no names, units or scaling. It is an example of a detector, measured on made-up images only.
- Format additions, all optional, so older editors open these projects and leave the files alone: `map-flags.json` (flags on maps) and `map-joins.json` (joined tables) in a project, the `builtFromParts` entry of a version built from parts, labelled bookmarks, and the reserved version State of a locked version. `bank-groups.json` is written as format 2 once a group is changed in this version; editors up to 0.0.12 then cannot show the project's bank groups, report a warning and leave the file alone. See `spec/ltproj`.
- A new file format, `.ltpack` version 1: a whole project as one file. It is published in `spec/ltpack`.
- Plugin interface 1 revision 7, Rust SDK 0.0.3: a detector can say how sure it is of each map it proposes, with `confidence`, a whole number from 0 to 100 (`NewMap::confidence`). The figure is about the structure only; a map without it is listed as "unscored" as before. Existing plugins keep working with no rebuild and no new approval. A plugin that must also run on older editors sets the field only when the context's `revision` is 7 or more.

## 0.0.12 - 2026-12-31

This release and the ones before it.

### Editor

- Selected cells are now easy to see. A map window fills them in your **Selection** colour with an outline round the block, and each cell keeps a strip of its own colour and its change mark. The hex view outlines the selection and boxes the cursor, and the 2D and 3D views mark the selected cells (up to 1000).
- In high contrast, the selected row of the project list, lit map list buttons and filter chips are readable, and edit mode in the hex view no longer looks like the normal cursor.
- Searching for a selection in another file runs in the background, is much faster and can be cancelled. The places it found stay listed while you step through them or copy.
- A copy that waits for the checksum coverage review says so, and then says whether it was written or cancelled. **Apply** in Import changes writes only the preview that was on screen.
- Projects, map packs, linked file lists and saved searches are always written in the newest format, and files from the current editor are read as they are. The conversion of projects from earlier editors, the **Update and open** prompt, the old "LTEditor Desktop" settings folder and recordings and layouts of earlier Analyser versions are no longer supported. An unsupported file is refused with a message and left as it was.
- `.ltdef` definitions are always written as version 1.2. Versions 1.0 to 1.2 are read.
- Imported vehicle and ECU details are filled in when a project is created, not each time it opens.
- Matching maps against a file shorter than a map no longer crashes.
- The hex view draws likely program code paler, so tables stand out as you scroll. Switch it with **Fade program code** on the **Hex view** tab.
- **Only rows with differences** hides every hex view row that matches the Original or your reference. **Show all rows** brings them back.
- **Value shading** tints hex view cells from the smallest to the largest value on screen, so smooth tables are easy to spot. It is off by default and is not drawn in a comparison.
- **Show checksum coverage** marks the bytes your checksum blocks cover and where the checksums are stored, in the hex view and on the overview bar. It is off by default.
- **Paste special** in map windows (`Ctrl+Shift+V`) adds the copied values, applies them as percentages, adds them to the Original, or writes only where they are higher or lower. The hex view's Paste window has the same choice for tab-separated values.
- Replace a breakpoint that adds little with a more useful one. The map is resampled for you, and the largest and mean error are shown before you apply.
- **Smooth** has options for strength, direction and keeping the edge cells. The `S` key smooths as before.
- Copy chosen properties of a map, such as scaling, unit, value table, folder or an axis, onto other maps. **Copy properties…** and **Paste properties…** show every change before it is made, and one undo takes it back.
- **Properties → Tools → Factor and offset from examples** works out a scale from two or more stored numbers and the values they should show, with the error of each.
- Define maps one after another: tick **Then select the space after it** in the define dialog. **Create several maps…** makes a whole run of maps with numbered names at a chosen spacing.
- Lines of a value table can have a colour and a tooltip, shown in the map window. Write `7 #FF8800 "Stays in third" = Limp home`. A definition file that uses them is written as version 1.2.
- Move a selected map in the hex view by holding **Alt** and dragging it, and hold **Ctrl** as you let go to duplicate it. **Drag map** in the right-click menu does the same for any editable map. Axes in the file move with it, and the bytes stay where they are.
- Saved searches can be sorted into folders, carry a note and be filtered. Export the library or one folder to a file and import it on another computer. Names you already use are reviewed first.
- Find can search every saved version of a project, or every open window. Open a hit to go to that version or window at the address.
- **Text strings** lists the readable text in a file, such as part and software numbers. Click one to select its bytes, or copy the text.
- **Calculator…** in Checksums works out every built-in sum and CRC over the selection or a typed range and lists where the memory already holds each result, in either byte order, as is, inverted or negated. **Use…** on a match fills in the new block form to review and add.
- The status bar shows the minimum, maximum, mean and sum of the selected cells in the current cell width, sign, byte order, factor and offset. Point at it for the unscaled sum and the 8-bit and 16-bit sums of the bytes. A narrow window shows the figures in the hover text only, and above 1 MiB of selected bytes the bar says count only.
- Deleted projects can be listed, restored or removed for good from the bin button beside **Refresh** in the project list. You can clear ticked projects or everything deleted more than a chosen number of days ago, and the editor lists exactly what will go before it deletes anything. A restored project comes back at the top of the projects folder.
- Results in **Search versions** and batch export have two new buttons. **Compare with this** opens the version beside the editor you are working in, and **Use as donor** lists its maps against that editor's file, ready to match, tick and send to Import changes.
- On Windows the editor installs itself. Open the downloaded file once: it copies itself to a folder for your Windows user, adds LlandowEditor to the Start menu, the desktop and Installed apps, starts from there and removes the downloaded file. No administrator rights are needed. A copy saved by an earlier release moves itself the same way after its next update. Remove the editor from Installed apps; projects and settings stay.
- A launch that finds a newer editor shows **Downloading and installing LlandowEditor** while it replaces the installed editor, removes the previous one and starts the new version. Nothing has to be clicked.
- An extension published since the last run is used by this launch. The editor fetches the publisher's list before it loads the extensions, waiting up to 2 seconds for the list and up to 20 seconds more for a build that has to be downloaded. A slower or unreachable site is not waited for: the cached builds load and the newer one takes effect at the next launch, as before.
- Updates are always on. **Update automatically** is gone from Settings, and a choice to switch updates off saved by an earlier build is ignored. General still shows what the check at this start found.
- The editor downloads every extension the publisher lists for this build at `/updates/extensions/list.json`, in the order of the list, instead of a single one. Adding an entry to the signed list adds an extension. Each one can still be disabled in **Workspace → Plugins**.
- Each side of the compare window has a reference menu in its title, **against Original** by default. Choose Original, none, any saved version of that side's project, or the other side. It sets what that side's own changes, the Difference views and copies as a difference or percent are measured against. It works for a saved version and for two open projects; an open project measures against its Original again when the comparison ends.
- The compare window opens at the project window's address. It used to open at the end of the file when the two windows drew rows of different heights.
- From a Difference view, the **Current** button shows the current values, as its label says. It used to show the Original's.
- **Maps…** in the compare window brings the project window, where the Compare maps box is drawn, to the front.
- A quick map copy still uses the definition at the aligned address after the Compare maps box has been opened, as long as nothing was matched or picked for that map there.
- Start in Workspace to browse projects and versions, manage open windows,
  configure the editor and manage plugins.
- Edit different versions of one project in separate hex windows. Each version
  has independent edits and recovery, with shared map definitions. The first
  additional writable draft requires a version index update that older editors
  cannot read.
- Compare two open editors or use **Global editor sync** with a signed
  hexadecimal byte offset per window.
- Browse all versions in **Open projects**. Review open windows before
  closing a project, and save, overwrite or discard changes in each editor.
- New Workspace and ribbon icons distinguish projects, versions and ECU tools.
- Edit several selected maps with a preview per map and a single undo step.
- Compare related code banks by map identity, Original values or bank
  spacing. Choose individual targets and cells to synchronise.
- Switch display and entry units independently for a map and its axes.
- Pin favourites by ECU family and hide advanced maps in **Simple** view.
- Create a project from LOW/HIGH binary files, edit the combined image
  and split the export using the saved order and original chip lengths.
- **Changed** and **Unchanged** include edits to stored X and Y axes. Each
  map using a shared axis reflects the edit, and edited breakpoints are
  highlighted in the table.
- **Interpolate** offers horizontal, vertical and bilinear interpolation
  from the four corners. Each operation takes one undo step.
- **Checkpoint** keeps a temporary restore point for a map's values and
  stored axes without changing Original.
- **Export file** now shows the destination, change counts, grouped findings
  and checksum status together, with confirmation and actions fixed below
  the report. It checks the proposed bytes against Original. Expand warnings
  about large edits, storage limits, invalid values, axis order, read-only
  or unconfirmed maps and unmapped changes to inspect the affected offsets.
- The editor and comparison window share **Map list** search, filters,
  folder and item type grouping, and map IDs. Compare filters each project
  separately. For two versions of one project, the list follows the active side.
- Each comparison pane has a clickable **Map locations** strip, and
  the ribbon can toggle map markings in A, B or both. Comparing another
  project's saved version loads its maps immediately.
- The bar between two compared files is laid out as in WinOLS, with
  larger buttons, bold section headings, and tick boxes for **Connect**,
  **Find** and **Copy**. With Find ticked the search arrows turn red where
  places are found and green where the files are lined up at one, and arrows
  that cannot apply are greyed with the reason in their tooltips. Copying a map
  opens a **Transfer values** box: Difference, Percent, Absolute or nothing,
  Even unchanged, only where the source is above or below the target, and
  **Transfer map structure**, which makes the map's definition in the other
  project when it has none (Shift skips the box and repeats the last choices).
  Each side steps to its first and last change as well as the previous and
  next.
- Comparing two separate projects with **Map list** on shows each project's
  maps in a list beside its own file, A at the far left and B at the far right.
  Each map is marked missing, differing or the same against the other project
  at the current offset. Click, Ctrl+click, Shift+click and Ctrl+A select maps,
  and **Transfer to B** or **Transfer to A** opens the Transfer values box for
  them: the missing maps' definitions are made when **Transfer map structure**
  is ticked, all values are written as one undo step, and skipped maps are
  counted and named. **Select missing maps** and **Select differing maps** in the
  ribbon pick them in one click.
- The title bar, ribbons and toolbars follow the **Text size** setting.
- The ribbon has the same tabs however an editor was opened. **Preflight**,
  **Mirror review** and **Sessions** are on the ribbon and in the command
  palette, and **Ctrl+S** saves a version.
- **Detect maps** runs all available sources, including online detectors,
  and imports new potential maps into separate packs in one undo step.
  Use **Copy maps…** in Map manager to copy selected definitions from a
  detected or imported pack into your default pack.
- The 2D view marks the visible hex range with a thin line. The current
  map is red, and narrow labels turn vertically. Both views mark stored
  X and Y axes only for the selected map.
- Projects (`.ltproj` folders) with a version tree, a chosen Original, a crash-safe
  edit journal, a single-writer lock, migration of older project formats with a
  backup, and export receipts.
- Hex view with 8/16/32-bit and float cells, either byte order, factor and offset,
  a linked 2D view, find and replace, selections, notes, bookmarks, pointer
  following, and differences against the Original.
- Map definitions with strides, bit fields, column-major storage, axes, reciprocal
  and formula conversions, value tables, symbols and fault tables; map windows with
  table, 2D and 3D views and previewed edits; a map manager; map names in several
  languages.
- Compare window with offset finding, and Import changes to carry values between
  files; project resize; several project windows.
- Checksum blocks (sums and CRCs) with verify and correct.
- Binary, Intel HEX and Motorola S-record in and out; WinOLS CSV and `.ltdef`
  import; `.ltdef` export; definition patches.
- WebAssembly plugin host with per-capability grants, limits, and a Plugins window.
- Help > About with the licence text, the source address and third-party notices.
- Plugin interface revision 4 (existing plugins keep working): provider states (ready,
  needs sign-in, needs configuration, unavailable); plugin settings with a form in the
  Plugins window, secrets kept in the operating system credential store; the `net`
  capability with declared hosts and an `http_request` import, held to HTTPS, port 443,
  exact accepted hosts, no redirects, verified certificates, public addresses only, and
  size, count and time limits; sign-in through an `[account]` (form or browser) with the
  session kept in the credential store; `install.serial` and `machine.id`; the grant
  screen lists hosts, account, settings and the services the editor calls without asking
  each time; a fifth example plugin, `account-demo`.
- A serial number for each installation, in Help > About with a Copy button.
- Extensions declare what they do and are not started until the user accepts it; a change
  to what they declare asks again; the Plugins window lists it and can withdraw the
  acceptance. New open-build dependencies: ureq, rustls and their tree (with the existing
  keyring, for plugin network and secrets).
- Settings and choices that cannot be read are never taken as permission: a
  damaged settings file is replaced by the defaults and the editor says so, a damaged
  extension choice file leaves a signed account disabled until you enable it,
  and a damaged plugins file does not reinstall a plugin you removed. The
  damaged file is copied aside as `<name>.unreadable-<hash>.bak` before it is
  replaced.
- Background work that cannot start, or stops after an internal error, now
  ends with a message instead of closing the editor or waiting for ever.
- The local MCP server sleeps while idle instead of waking 80 times a second.

### Project

- Licence: AGPL-3.0-only for the editor, MIT for the plugin SDK, CC BY 4.0 and MIT
  for the format specifications (see LICENSING.md).
- File format specifications for `.ltdef` and `.ltproj` with JSON Schemas, examples
  and a validator (`spec/`).
- Plugin SDK (`crates/le-ext-sdk`) with four example plugins.
- Plugin interface 1 revision 3 (additive; existing plugins run unchanged):
  plugins can declare services (checksum, identify, file-convert, map-convert) in
  `plugin.toml`, with a new `input.read` capability and the host imports
  `input_len`, `input_read`, `result` and `output_write`; two new examples,
  `sum16-checksum` and `hexdump-import`. A manifest may name the `revision` it
  needs, a `contract` per service and an informational `min_editor`; the editor
  decides compatibility before anything runs and says which number is wrong.
  The context JSON now carries `revision`. See `docs/PLUGINS.md`.
- A registry of providers (`ServiceRegistry`) for checksum methods, identifiers,
  file and map converters and detectors, filled from granted plugins and from
  native extensions (`Extension::provide`).
- Every flow that can use a provider now asks the registry, so a service of a sandboxed
  plugin or a compiled-in extension works as a built-in one does:
  - Checksums window: the method list names each provider; Verify and Correct run off the
    UI thread and a correction is one undo step; a block whose provider is missing, not
    granted or not ready shows "cannot be checked" with the reason and is never counted as
    passing; Export names such blocks; a receipt records the provider of each such block
    (optional `checksumMethods` in `receipts.json`).
  - New project, Import as version and dropping a file use file converters: one match is
    used, several ask, a converter that is not ready is named with its state, a file with
    several binaries asks which; the original is kept in the project with who converted it
    (attachment kind `convertedFile` with an optional `conversion`); errors leave nothing behind.
  - Map import uses map converters through the ordinary `.ltdef` reader, preview and apply;
    the pack records the converter (optional `source.converter`); the file dialog lists the
    extensions converters declare.
  - Identification asks ready local identifiers when online identification is not available or
    the user asks (command palette); the highest confidence wins, the answer is saved marked
    with its provider; the title bar no longer says "ECU identification pending" when nothing
    can identify.
  - The scan report explains which sources could not run.
  - The Plugins window lists, for each plugin and extension, the services it provides, their
    state and where they are used, the services left out and why, and a Providers overview.
  - `docs/PLUGINS.md` has a section on where the editor uses each service; the project format
    and `spec/` document the new optional fields.
- Plugins are compiled on a background thread and show "checking…" until done;
  modules are limited to 16 MiB, WebAssembly features are pinned, and runs are
  bounded in the maps and edits they may propose.
- A native extension that panics is stopped for the rest of the run with a note,
  and the editor carries on without it; a map detector that panics reports an
  error instead of closing the editor.
- CI for Windows, macOS and Linux, a performance bar, fuzz targets, dependency
  licence checks and a generated `THIRD-PARTY-NOTICES.md`.
