# Exports and reports

This page covers writing the working copy to a file for the ECU, the checks made on the way, and the reports and other files the program can save.

## Export file

Open the **Project** tab > **Files** > **Export file…**.

1. Choose a name and a place. The suggested name is the project name and the working version name, with `.bin`. To have another name suggested, see **The suggested file name** below.
2. The file type follows the extension you give.
3. Read the review window **Export file**.
4. Tick the confirmation box and press **Export**.

| Extension | Format |
|---|---|
| `hex`, `ihex` | Intel HEX |
| `s19`, `s28`, `s37`, `srec`, `mot` | Motorola S-record |
| anything else | Binary |

For Intel HEX and S-record the window has the field **Data address (hex)**.

### The suggested file name

Open the settings and choose **General** > **Export file name**. **Template** takes the same placeholders as the batch export: `{project}`, `{version}`, `{element}`, `{hash}`, `{id}` and `{n}`. An example under the field shows the result as you type. **Standard name** goes back to the usual name. You can still type any other name when you save.

### The review window

**Pre-export checks** compares the image with the Original. It counts **Changed maps**, **Changed bytes** and **Unmapped bytes** and lists findings, such as **Values outside map bounds**, **Read-only maps changed**, **Large changes** and **Changed bytes outside checksum coverage**. Selecting an offset in a finding cancels the export and opens the hex view there.

**Checksums** reports on the blocks defined in [Checksums](checksums.md). A wrong or unchecked checksum does not stop the export. Only the tick is needed. With no blocks defined the program warns in these words:

**Checksums are not calculated. An ECU may reject a file with incorrect checksums or fail to start. Verify the checksums before writing this file to an ECU.**

The tick then reads **I understand that checksums are not checked, and I take responsibility**. With blocks defined it reads **I understand the limits of these checks and take responsibility**.

### Correct the exported copy only

With blocks defined, press **Preview local checksum corrections**. The window shows the checks again for the corrected copy. Tick **Use local corrections in the export only**. The working image stays unchanged and the button reads **Export corrected copy**.

If an account extension is connected, the window also has the section **Checksum check** with the button **Check checksums**. See [Extensions, plugins and online services](extensions.md).

### After writing

The program reads the written file back and compares it with the reviewed image. If they differ it reports that the export verification failed and that no receipt was issued.

### Export receipts

A writable project records each export. The window footer says **Export receipt saved with project**. A read-only project shows **Read-only project · no receipt**.

To see them, open the **Project** tab > **Versions** > **Versions…**, select a version, open **Files** and expand **Exports**. See [Projects and versions](projects.md).

### LOW and HIGH chip files

For a project made from LOW and HIGH files, tick **Split into LOW and HIGH files**. Two files are written, ending `.LOW.bin` and `.HIGH.bin`. An existing file is never replaced.

## Preflight

**Project** tab > **Review** > **Preflight** opens **Working image preflight**. It runs the same checks as the export window and verifies the checksum blocks, without exporting. Press **Refresh checks** after an edit.

## Change report

**Project** tab > **Review** > **Change report…** writes a PDF of what changed from the marked Original to the working image.

- **Limit map and byte details to the current hex selection** reports only the selected bytes. Select them in the hex view first.
- **Include client name and job number** adds both to the report.

Press **Save as PDF…**, or **Print**. A saved report never replaces an existing file.

The PDF holds the project and memory, the SHA-256 of the Original and of the working image, the matching export receipt if there is one, checksum coverage, each changed map with a chart, and a table of changed bytes. It lists up to 256 changed maps and 4,096 single byte differences.

## Printing

You can print three things, or save each as a PDF:

| What | Where |
|---|---|
| A map, as its window shows it now | The map window > **More** > **Print…** |
| The hex view | **Project** tab > **Review** > **Print hex view…** |
| The change report | **Project** tab > **Review** > **Change report…** |

For the hex view, choose **The rows in view** or **The selection**. Changed cells are marked on the paper as on screen.

**Print** hands the page to your PDF viewer to print. Where the viewer has no print command, the PDF opens so that you can print it from there. **Save as PDF…** writes a file.

## Memory explorer

**Project** tab > **Review** > **Memory explorer…** has two views. **All memories** shows every memory of the project, read-only. Click a row to go there in the editor. **Mirror ranges** reviews pairs of ranges before any difference is copied.

## Project toolbar

**Project** tab > **Review** > **Project toolbar…** pins **Compare**, **Mirror review**, **Preflight** and saved edit sequences to a bar above the editor. The pins are saved in the project.

## Batch export

In the Workspace project browser, press **Batch export…**. The window **Search versions and batch export** opens.

1. Select the saved versions to export.
2. Press **Destination…** and choose a folder outside the project folders.
3. Set the **File template**. It may use the placeholders `{project}`, `{version}`, `{element}`, `{hash}`, `{id}` and `{n}`.
4. Press **Preview batch**.
5. Tick **I accept that some checksums may be wrong or unchecked** and press **Export selected binaries**.

A batch writes binary files only, from saved versions, with no corrections. Each binary gets a receipt file beside it. No existing file is replaced.

The batch runs in a window of its own, with progress and a result for each file. **Stop** ends it between files. When it has ended, **Copy results** and **Save results…** keep the list. The batch goes on if you close the **Search versions and batch export** window.

## Other files you can save

| What | Where |
|---|---|
| A map pack as a definition file (`.ltdef`) | Right-click the pack in the map list > **Export definition…** |
| A map pack as CSV, one line per map | Right-click the pack > **Export as CSV…** |
| The values of a map as CSV, with axes, name and unit | The map window > **More** > **Export as CSV…**, or right-click one or more maps in the map list > **Export values as CSV…** |
| The project list as CSV | **Projects** page > **Export list as CSV…** |
| A whole project as one file (`.ltpack`) | **Project** tab > **Files** > **Save as one file…**. See [Importing and sharing projects](import.md) |
| Checksum profiles and naming rules | Their lists have **Export…** and **Import…** |
| Your settings | See [Backup and upkeep](backup.md) |
| Colours | **Help** tab > **Settings** > **Colours…** > **Export…** and **Import…** |
| Saved searches | **Find** ({key:find}) > **Saved searches** > **Export** and **Import…** |

Colours and saved searches are saved as `json` files.
