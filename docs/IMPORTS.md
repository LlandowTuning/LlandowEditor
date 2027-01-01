# Importing files and finding maps

With a writable project open, drop an `.ltdef` file onto the editor, choose
**Maps → Import map list…** or use **File → Import definition…**.
The editor reads LTDef locally without an account or plugin. Choose the
original memory if the project has more than one.

For other map formats, the editor checks enabled converters. Choose one
when several recognise the file. Each provider controls its own sign-in
requirements. If conversion fails, the editor stops the import. **Find maps**
uses all enabled map providers that are ready to run.

## Choose the operation

| Entry point | What happens |
| --- | --- |
| Open, recent projects, workspace restore, opening a native project folder or raw bytes | Read existing work locally. The library command to copy a native `.ltproj` folder is a local copy. Existing account identification settings still apply to opened projects. |
| Import WinOLS, New project with only `.ols` files, or dropping WinOLS projects on the workspace or an editor window | A screen shows how many files and how much data would be sent. Online conversion starts when you tick that you may send them and press **Start**. Each archive creates a separate project. |
| Import WinOLS folder, or dropping a folder on the workspace or an editor window | The folder and its subfolders are read locally. The same screen then asks before anything is sent. |
| New project with other images, image drop without a project or `--new-project` | One raw, Intel HEX or S-record image goes straight to the New project screen: with the account extension it is scanned without a click, without it the editor reads it locally. Groups, chip pairs, map lists and files a plugin can read: choose a converter, review the images and select the Original. A command-line destination still requires review. |
| Import as version, version picker or image drop on a writable project | Choose a converter and review the selected file. Check the returned image, alignment, gaps and any resize effects before adding a version. A version import targets the selected memory. Automatic version identification is limited to the first memory. |
| Import project → Folder of binaries | The folder is read locally and a plan is shown: which files become one project, which is the Original and which are versions. Nothing is sent, and nothing is written until **Start**. See [A folder of binaries](#a-folder-of-binaries). |
| Opening or dropping a ZIP | The ZIP is listed without unpacking it by hand. A project in it is copied into the projects folder; binaries and other files go through the entry points of this table, one at a time or together. See [A ZIP](#a-zip). |
| Import project → Project file (.ltpack), dropping a `.ltpack`, or naming one on the command line | Every file in it is checked, then the project is copied into the projects folder under a free name and opened. Local. See [A project as one file](#a-project-as-one-file). |
| LOW/HIGH | Choose both dumps and the interleaved or contiguous order. Choose a converter for the pair, review the combined image and create the project. The native project keeps both inputs and stores the order and lengths for split export. |
| Open a flash container | Choose **Import as project…** for a native WinOLS project or extract a binary to save locally. Other supported containers can start a new project from the verified extraction. |
| Maps menu, map list drop, definition file drop or Patches | Read native LTDef locally or choose an available converter. Inspect the pack, placement and any losses before importing or updating. |
| Maps → Import map list… with an `.ols` file | Review the saved maps against the selected Original and update just the imported pack. |
| CSV drop | Choose map list to submit a WinOLS export or Analyser to play a log locally. Log files opened directly in Analyser stay local. |
| Find maps from the top bar, Maps pane, ribbon or map manager | Search the active memory with all ready providers and review their results together. |
| Structural scan or K scan | Configure a targeted search. K also lets you define a map manually. Selecting or opening a known map does not start a scan. |
| Compare maps, automatic map following, bank matching or Import Changes with automatic correspondence | Choose **Match maps** or **Find related maps**. Review the suggestions and choose between alternatives. Matching only uses the images and definitions shown for that comparison. Changing the inputs invalidates the result. |
| Compare and Import Changes with explicit addresses or already chosen maps | Cursor links, selection, offsets, arithmetic, preview, validation and applying edits are local. Existing manually selected bank groups can also be edited locally. |

### Project files

The editor reads raw images (`.bin`, `.ori`, `.mod`, `.rom`, `.img`),
Intel HEX and Motorola S-record itself, with no plugin, extension or
account. HEX and S-record keep their blocks and base address, and gaps are
filled with FF. For a single image in a new project nothing needs choosing:
if the account extension is enabled and signed in, the image is scanned
at once and the editor continues to the New project screen when the
result needs no choice. Otherwise the editor reads it locally and goes
straight to the New project screen. When a plugin also recognises the file,
the editor asks which converter to use, because a plugin receives the file
only after you confirm. `.hexdump`, WinOLS projects and CSV map lists still
need a plugin or the extension.

Use **New project** or **Import file…** to choose an image. The picker
includes formats declared by ready file converters. If several providers
recognise the file, choose one. **Convert** runs the selected plugin or
extension. It receives the filename and the selected file, including the
full contents once you confirm. Its own permissions and sign-in requirements
apply. No separate account is required. A failed conversion stops the import.

**Scan** uses the account service and sends the inputs listed
in the dialog. A version import can include the parent image for alignment.
The service supports raw `.bin`, `.ori`, `.mod`, `.rom`, `.img`, Intel HEX
(`.hex`, `.ihex`), Motorola S-record (`.s19`, `.s28`, `.s37`, `.srec`, `.mot`)
and `.hexdump`. Its HEX and S-record results preserve sparse blocks and base
addresses. A file plugin returning flat bytes cannot supply a sparse layout.
Check the format, placement and any gaps before continuing.

For a group, choose up to twelve files. A plugin must recognise every image
in that group. A companion WinOLS CSV also needs a compatible map converter
when using plugins. Llandow Tuning handles the CSV in the same job as the
images. A companion LTDef always stays local. Choose the image that the map
list describes, then review and select the child versions you want. The
project keeps the reviewed inputs and the selected map list.

In Projects, choose **Import project… → WinOLS projects (.ols)…**. Select the files together
or drag them onto the workspace or an editor window. To add a version to an
existing project instead, use **Import as version**. The editor imports up
to five projects at a time through the signed-in service. If one import
fails, the others continue. Duplicate names get numbered folders.

The run has a window of its own, **WinOLS import**. It does not block the
program: leave it open beside your work, or close it and bring it back with
**Show** while the run goes on. It shows each active file and its stage.
**Stop** ends the run: files that are under way may still finish, and the
rest stay not imported. Saved projects stay in place. Closing the program
while an import is running asks first.

When the run ends, the window lists every file with its result: the project
made, or the reason it failed, and what was left out. **Copy results** copies
the list and **Save results…** writes it as a CSV file. **Open the folder of
new projects** shows what was made. **Retry** sends again only the files
that failed; a file that was imported, skipped or never reached is not sent.

Nothing is sent until you tick **I have the right to use and send these
files** and press **Start**. **Cancel** sends nothing. Above 500 files the
editor asks a second time.

A stored image that has another size than the Original cannot be a version
of it. The import leaves it out, with any version stored under it, keeps the
rest and names what was left out in the result.

### A folder of WinOLS projects

Choose **Import project… → WinOLS folder…** in Projects, **Import WinOLS
folder…** on the start screen, or drag a folder onto the workspace or an
editor window. A service that offers the `.ols` conversion must be available,
otherwise the editor says why and does not read the folder.

The editor reads the folder and its subfolders, leaving out links, hidden
entries and `.ltproj` folders. It takes the `.ols` files and counts the other
files by extension. It does not send a file that:

- was imported before: its content matches the `importSha256` property of a
  project in the projects folder, or the source file such a project keeps;
- has the same content as another file in the folder;
- is empty, unreadable or over 256 MiB;
- would make a project path too long for Windows.

The projects go into a new folder in the projects folder, named after the
chosen folder, with the same subfolders. Folders more than four deep become
part of the project name. Two files are converted at a time. A file that
fails is listed with its reason, and **Retry** sends the failed files again.
Import the same folder again to send only what was not imported.

Project, version and map imports accept WinOLS archives up to 256 MiB each.
A version import can also include a parent image up to 64 MiB. The converter
can return up to 64 files of at most 64 MiB each, 256 MiB in total.
The map definitions count as one of these files. **Flash container…** has
a separate 128 MiB WinOLS extraction limit. For larger archives use
**WinOLS projects (.ols)…**.

When the service supports ECU identification, it checks the verified
Original from each WinOLS project. If ECU fields are missing, the service
can send that image to ECUInfo to fill them in. A complete header is
checked on the gateway. Saved values take precedence. If identification
is ambiguous or disagrees with the saved ECU make or model, the project
keeps the saved properties.

The editor verifies the returned native project before saving it. It keeps
the Original, all recovered versions, their relationships, source dates,
comments, any recovered map pack and the original archive. Double-click a
project in the list to open it.

For a single image from an archive, drop it on an open project to select the
version and review placement. In **Open a flash container**, choose
**Import as project…** to bring in the whole project instead.

The editor never submits a project folder. Account identification can use
the Original's fingerprint and a VIN inferred from the filename or local
folders. The account disclosure covers retention of online inputs.

### A folder of binaries

Choose **Import project… → Folder of binaries…** in Projects and pick the
folder. The editor reads it and its subfolders and shows a plan before it
writes anything. Nothing is sent anywhere.

Files belong to one project when they have the same length and

- are in the same subfolder (untick **Files in the same subfolder belong
  together** to leave this out), or
- have the same name with an addition such as "stage1" or ".ori", or
- have nearly the same content.

The plan names the Original of each project, the versions, and the reason
for each choice. You can make another file the Original, move a file to
another project, make it a project of its own, or leave it out. Where the
editor cannot tell which file is the Original it asks you to choose; the
other projects are not held up. With **Fill in vehicle and ECU details from
file and folder names** ticked, a VIN, a make, a licence plate or an ECU type
in a name goes into the project's details.

**Start** creates the projects in a new folder of the projects folder, named
after the folder you chose, with progress, **Stop** and a result for each
project. Identical copies of a file are left out and counted. The files in
the chosen folder are only read, never moved or changed. An existing project
is never overwritten. Logs, map lists, plugin packages and projects in the
folder are listed as not taken. WinOLS files are counted and left for the
WinOLS folder import. If the editor is closed or stops during a run, a
folder whose name starts with `.importing` can be left behind in the new
folder; it is not removed automatically.

### A ZIP

Drop a ZIP on the workspace or an editor window, or choose it in a file
dialog that takes an ECU file. The **Open a ZIP** window lists what is
inside.

- A project folder in the ZIP is opened as a new copy in the projects folder.
- Binaries and other files can be opened one at a time, or several together
  as one new project or as WinOLS imports. What follows is the ordinary import
  for that kind of file, with its own review and, for WinOLS, the screen that
  asks before anything is sent.

A ZIP protected by a password, a damaged one and an unsafe one (for example
with paths that lead out of the archive) is refused with the reason. A ZIP
inside a ZIP is not opened. The chosen files are unpacked into a temporary
folder, which is removed when the window closes.

### A project as one file

**Project → Files → Save as one file…**, or **Save project as one file…** in
the right-click menu of the project list, writes the whole project as one
`.ltpack` file. The form says what goes in: the project with its client and
vehicle details and notes. Linked files and saved versions can be left out.
Edits not saved as a version go in as they are. The project itself is not
changed.

To open one, drop it on the editor, choose **Import project… → Project file
(.ltpack)…**, or name it on the command line. The editor checks every file
against the list in the pack, copies the project into the projects folder
under a free name and opens it. A file that is damaged or was changed, or
one saved by a newer LlandowEditor, is refused with the reason and nothing
is imported. Import paths recorded in the project travel with it, as they do
in a copied project folder.

The format is specified in `spec/ltpack`; editor notes are in
[LTPACK-FORMAT.md](LTPACK-FORMAT.md).

### A file that looks like a bad read

When a binary is read in, the editor looks for signs of a bad read: nearly
all one value, repeated blocks, or a stuck address or data line. It says so
on the New project form, when a file is imported as a version, and in the
Overview window. It is a warning only: some ECUs store two copies on
purpose. A WinOLS import shows no such notice.

### Maps from your own projects and definition files

Two local sources offer maps for a project that has none. Neither sends
anything, and both end in the ordinary import review, so nothing is added
until you accept it.

- After a project is made from a file, the editor looks through the projects
  folder for projects made from the same file, or one with at least 95% of
  its bytes equal, that have maps. **Maps → Maps from similar projects…**
  shows the same list at any time. A merely close file is reviewed with the
  warning that it fits by length only. Switch the automatic look off in
  **Preferences → Projects folder**.
- Set a **Definitions folder** in **Preferences → Projects folder**. When a
  project without maps is made or opened, the editor offers a definition
  (`.ltdef`) from that folder, subfolders included, that was made for exactly
  that file, or for the same ECU software number and file length. **Maps →
  Definitions for this file…** does the same at any time. The folder is only
  read.

### Refreshing WinOLS maps

Open the existing project. Choose **Maps → Import map list…**, select the
`.ols` file and choose **Convert**.
Only the selected archive goes to the project converter. Its first image
must match the selected Original. Review the pack and choose **Update pack**.
This leaves Project maps, other packs, binary images and versions alone.
You can undo the update.

For a pack delivered with a native project, use the original archive on the
first refresh. The editor verifies it against the retained input and links the
pack to the selected path. Later revisions at that path can update the same
pack if the Original still matches. **Import** creates a separate pack.

### Definitions and patches

A native LTDef goes straight to review. A registered plugin or extension
can add formats using [map-convert](PLUGINS.md). Choose **Convert** to use
the selected converter with the file and target memory. The editor checks
the returned LTDef before showing the same import preview.

For a Llandow Tuning conversion, choose **Convert**. It sends the selected file and original ECU bytes.
Both can be retained even on failure. For a KP file, the explicitly
selected older converter sends the file and original ID, length and digest
without uploading the image. No automatic retry changes the data sent.

- For A2L, leave placement empty for automatic placement or enter a hex
  base or up to 64 lines such as `800000:0:1000` for processor address,
  file offset and length. Check both sides of each range.
- KP and XDF use the existing conversion service. WinOLS CSV must be a
  semicolon map export. Check the report for unsupported layouts, limits
  and conversions before using the definitions.
- RomRaider ECU XML must include the referenced definitions and scales
  in the same file. The service cannot follow references on your computer.
  Check inherited definitions, skipped tables and any omitted conversions.
- Import one BinToolz `.btp` patch file per review. Importing the patch
  definition leaves the bytes unchanged. Check the expected bytes and use
  Apply or Remove for a separate undoable edit.

### Recognition and review

The folded map on the top bar toggles the Maps pane.

- **Project maps** is the default editable set. It stays visible when empty.
  Right-click it and choose **New map set** for another local set. Older
  projects keep their original default pack, now shown as **Project maps**.
- Each provider has a branch for its read-only packs and any saved
  diagnostic report.
- **Imported maps** contains a separate read-only pack for each converted
  file. Its label includes the filename and the converter when known.

Use **Map sources** beside the filter button to show or hide Project maps,
Imported maps or an individual provider in the tree and hex view. Hiding
a provider also hides its saved DTC entry. **Show all sources** restores
these groups and keeps your search and each pack's own switch intact.
These choices apply to the current view. They do not start a scan or
change the saved project.

Choose the map with a magnifying glass, **Find maps**, to start a search
immediately. The same action is available in
the Maps pane. Each ready provider runs with its defaults on the active
working image. Local detectors run locally. Online providers can receive
the whole image under their granted permissions. Opening a project does
not start this search.

Review the results by source. A failed provider leaves the other results
available. If a provider offers a targeted structural search, choose
**Maps → Structural scan…**. Search for structures, start at the
cursor, follow an address table or find related maps. A selection limits
the analysis to those ranges. The upload includes the full working image.
**Advanced settings** contains the relevant options, map rules, axis
profiles and reusable presets. Loading a preset never starts a scan.

The preview shows complete, read-only packs from each source. Search only
filters the preview. Choose **Sync map packs** to apply all changed packs
as one undoable step. Each pack stays separate, even when several describe
the same address. Identifying the working image leaves the original
project identity unchanged.

Use **Resync from provider** on a detector pack to request a fresh snapshot
from its provider alone. A provider can return several groups together.
A complete result for the active memory replaces the old entries,
including changes and removals. A successful empty result clears that memory.
An unavailable or invalid group leaves its last good snapshot in place.
Targeted scans preserve entries outside the returned addresses.

In **Import map list…**, review the placement and any losses, then import
the whole pack. Reimporting the same path for
the same original memory updates the pack. A moved file or an older pack
without a source key creates a separate pack. The editor never guesses
ownership from a pack title.

Right-click an imported or detected map in the hex view, 2D view or Maps
pane and choose **Map properties…**. The same button is in the open map.
Edit the definition and choose a personal set in **Save to**. **My maps**
uses the default set under **Project maps** unless you already have a
separate set named **My maps**. Choose **Save** or press Enter to open
the editable map and hide the source definition. One Undo reverses both
changes. Cancelling leaves the original visible.

Choose **Hide map** to put a source map aside without saving a copy.
Find maps, provider resync and reimporting the same source respect that
choice in this project. Right-click its source pack and open **Hidden maps**
to restore one or all. **Delete map** removes a personal definition and
leaves any hidden original hidden. These actions leave file bytes unchanged.

To copy several maps at once, use **Copy to…** on a pack, choose a local
set and select **Copy selected**. Bulk copies leave the source maps visible.

**DTC table** lists diagnostic codes, states and available locations for
the reviewed image. Completed results save with the project, including a
result with zero codes. **Saved DTC table** in the provider’s branch
opens the report offline for the same memory and image. It also works
in read-only projects. A failed lookup leaves the saved report intact.
**Retry identification…** repeats the identification request and preserves the other providers’ results.

Choose **Map view** beside the search box to group maps by folder or type, show IDs, use favourites or protect advanced maps. The filter button narrows the list by content, changes or review status.

### Other uses of import

Looking up an existing favourite or binding uses saved definitions. It does
not interpret raw bytes as a new map. A clipboard edit, a manual definition,
opening known definitions, editing
a saved group, project save, export, undo, replaying logs, loading editor
preferences and installing a plugin package are separate local operations.
Plugin package permissions and account services have their own reviews.
Standalone SDK tests may exercise converter and detector contracts.
Installed detectors participate in explicit **Find maps** searches.
Native LTDef imports work offline. Other formats need a compatible provider.
Command and MCP queries can inspect existing candidates and known links.
They do not start a search for a new interpretation.
