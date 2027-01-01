# Projects and versions

A project holds one ECU file, its versions, its maps and its details. This page covers the project list, making and importing projects, saving and managing versions, and closing.

## The project list

The **Projects** page of the Workspace lists every project in the projects folder.

- Type in the search box to search name, plate, make, engine and ECU.
- The tabs **All**, **Today**, **Last 7 days**, **Last 30 days** and **Needs attention** narrow the list.
- Click a column heading to sort. Click it again to reverse the order. Right-click a heading for **Filter…**, **Clear this filter** and **Hide this column**.
- **Columns…** chooses which details are shown as columns and in what order.
- **Export list as CSV…** saves the projects as listed, in the current order, with all their details.

Select a project to see its versions and details in the pane on the right. Double-click the project, or press **Open**, to open it. Select a version in the pane and press **Open in new hex window** to open the project at that version.

**Properties…** in the details pane edits the vehicle, engine, ECU, client and notes without opening the project.

To check or update many projects in one pass, or to keep a copy of the whole projects folder on another disk, see [Backup and upkeep](backup.md).

**Delete…** moves the project to the **Deleted projects** folder. Nothing is erased. Press **Deleted projects…** on the toolbar, then **Restore** to bring a project back.

## Make or import a project

- **New project…**: choose an ECU file, check the form and press **Create**.
- **Import project…** > **Project folder (.ltproj)…**: copies an existing project folder into your projects folder and opens the copy.
- **Import project…** > **WinOLS projects (.ols)…**: imports one or more files as separate projects.
- **Import project…** > **LOW/HIGH chip files…**: opens **New from LOW/HIGH files**. Choose the two chip files, choose the byte order and press **Combine files**. Interleaved files must be the same size.
- **Import project…** > **Folder of binaries…**, **WinOLS folder…** and **Project file (.ltpack)…**: see [Importing and sharing projects](import.md).
- Drag and drop: drop an ECU file on the program to make a project from it, or drop a project folder to open it. Dropped on an open project, an ECU file is imported as a version. A ZIP can be dropped as it is.

When a new file looks like a bad read, the **New project** form says so. See [Importing and sharing projects](import.md).

## Fields of your own

Open the settings and choose **Project fields**. Under **Add a field**, type a **Name**, choose whether the field holds text, a number, a date or yes/no, and press **Add field**.

Your fields appear on the **Own fields** tab of **Project properties** and **New project**. **Columns…** can show them in the project list, where they are searched, filtered and sorted like the built-in details. They are also in the list's CSV file. A project that arrives with a field your computer does not know still shows it, as text.

## The Project tab

In a hex window, the **Project** tab has these groups:

| Group | Commands |
|---|---|
| **Project** | **Properties**, **Open folder**, **Close editor** |
| **Files** | **Import file…**, **Export file…**, **Save as one file…** |
| **Versions** | **Working version**, **Save version**, **Versions…** |

It also has the groups **Integrity** and **Review**. See [Checksums](checksums.md) and [Exports and reports](exports.md).

## Drafts and Save version

Your edits are written to disk as you work. They form a draft on top of the working version. The status bar shows **saving…** while an edit is being written, then **unsaved edits** until you save a version, and **saved** when there is nothing to save. After a crash the draft comes back when you open the project.

Press {key:save-version}, or **Project** tab > **Versions** > **Save version**, to make a new named version. Give it a **Name** and **Notes** and press **Save**. The version you started from stays unchanged.

To throw the draft away, open **Versions…** and press **Discard edits…**.

## The Versions window

**Project** tab > **Versions** > **Versions…** lists every version. Tick **As tree** to see which version was made from which. Double-click a version to compare it with the working copy. Right-click, or press **More**, for further actions.

| Action | What it does |
|---|---|
| **Open in new hex window** | Edits that version in its own window. Maps are shared. Edits and undo stay separate. |
| **Compare** | Shows the saved version beside the working copy. |
| **Work from this** | Moves this window's working copy to that version. If you have unsaved edits, you are asked to save or discard them first. |
| **Set as Original** | Differences are measured from this version from now on. |
| **Properties…** | Opens **Version properties**: **Name**, **State**, **Output (PS)**, **Output (kW)**, **Max torque (Nm)** and **Notes**. |
| **Combine versions…** | Makes a new version from two saved versions and a shared base. You preview the result and settle each conflict. |
| **Mark as finished (locked)** | Protects the version. See below. |
| **Duplicate** | Makes a copy of the version. |
| **Delete…** | Deletes the version. This cannot be undone. Versions made from it stay. |

The **Working version** list on the ribbon offers **Switch**, **Compare** and **Open window** for each version.

### Locked versions

A version marked **Finished (locked)** shows a padlock. It cannot be saved over or deleted, and the project cannot change size while it is locked. To change it again, choose **Unlock…** and confirm. LlandowEditor 0.0.12 and earlier show the lock as the **State** text and keep it, but do not enforce it.

### A version built from parts

**New version from parts…** in the **Versions** window builds a version from a base version and two or more part versions, for example one version for each change you sell. The project needs at least three saved versions.

1. Choose the **Base** and type a **Version name**.
2. Under **Parts**, tick the versions made from that base. They are put together in the order you tick them.
3. Press **Preview changes**. Where two parts change the same bytes, choose which to keep.
4. Save the new version. It is a child of the base.

When a part changes later, the version is marked **Out of date**. **Rebuild…** makes its image again from the parts as they are now. It uses your earlier choices where they still fit and asks where they do not. A built version cannot be edited by hand. **Detach…** turns it into an ordinary version.

## Import a file as a version

Use **Project** tab > **Files** > **Import file…**, or drop the file on the hex window. The steps are **1. Information**, **2. Size** and **3. Properties**. The size step appears only when the file and the project differ in length. If a version already holds exactly these bytes, the program says so. After the import, the new version is shown beside your working copy.

## Closing

**Close editor** on a window with unsaved edits asks what to do:

- **Save as new version…** keeps the edits as a new version.
- **Save over version…** replaces the bytes of the current version. It is not offered for the first import or for the version marked Original.
- **Discard** drops the edits.
- **Cancel** keeps the window open.

## Open projects

The **Open projects** page of the Workspace shows what is open. **By project** lists projects with their versions. **By window** lists every hex window. There, tick **Sync scrolling** on windows to move through them together, and set an **Offset** where the files are shifted. **Sessions…** saves the set of open project windows under a name and restores it later. Drafts are not part of a session. **Close project** closes all windows of one project.

Closing the Workspace while hex windows are open minimises it. To leave the program, go to the **Help** page and press **Exit LlandowEditor**.
