# Troubleshooting

This page lists common problems by what you see, with what each means and what to do.

## A file will not open

The editor names the reason:

| Message | Meaning |
|---|---|
| The file is empty | The file has no bytes. Read it from the ECU again. |
| Cannot read the file | The system refused. The reason follows the message. |
| The file is over the limit | One memory can hold at most 64 MiB. |
| Not an LlandowEditor project | The folder has no project manifest. |
| Written by a newer LlandowEditor | Update the editor, then open it again. |
| No longer there | The project was moved or deleted. |

Open one binary file at a time. To open several projects together, select only `.ltproj` folders.

A ZIP can be opened as it is. A ZIP that is protected by a password, damaged or unsafe is refused with the reason. A project file (`.ltpack`) that is damaged, was changed, or was saved by a newer LlandowEditor is refused in the same way, and nothing is imported. See [Importing and sharing projects](import.md).

If the editor warns that a file looks like a bad read, read the ECU again if you can, and compare the two files. It is only a warning: some ECUs store two copies on purpose.

A file type the editor does not read itself needs a converter. See [Extensions, plugins and online services](extensions.md).

## A project opens read-only

The title bar shows "read-only:" and the reason.

| Reason shown | What to do |
|---|---|
| another LlandowEditor has it open for writing | Use that window, or close it and reopen the project. |
| the unsaved-edits journal is damaged | The message gives the damaged line. The project stays read-only so nothing more is lost. |
| reopen the project to recover an interrupted pack edit | Close the project and open it again. |
| reopen the project to recover an interrupted version overwrite | Close the project and open it again. |
| the project folder cannot be locked for writing | Check that the folder is not write-protected. |
| opened read-only | The project was opened that way on purpose. |

In the project list, a project that is open in another window is marked **Open elsewhere**. Choose **Show its window** to bring that window to the front.

While a project is read-only you cannot paste, import, or save notes. See [Projects and versions](projects.md).

A version marked **Finished (locked)** cannot be saved over or deleted. Choose **Unlock…** in the **Versions** window first. A version built from parts cannot be edited by hand until you choose **Detach…**. See [Projects and versions](projects.md).

## The update check cannot connect

If your network needs a proxy, open the settings, choose **General** > **Network** and press **Test**. It says what happened. See [Updates and privacy](updates.md).

## After a crash

Open the project again. Your draft comes back by itself, with no question to answer. If one edit was being written at the moment of the crash, you may see the note "an edit interrupted by a crash was not kept; every acknowledged edit was".

At the next start the editor asks whether to send a crash report. See [Updates and privacy](updates.md).

### Where crash.log is

Each crash is added to the file `crash.log` in the per-user settings folder, newest last. Each entry starts with the time and the build. [Updates and privacy](updates.md) says where that folder is.

## "The project could not be saved"

The editor could not write your edits to disk. Closing now loses any edits that have not reached the disk. You have three choices:

- **Save current bytes as a new .bin…** writes the bytes now shown for the active memory to a new file. It holds no other memories, no maps and no history, and its checksums are unchecked. See [Checksums](checksums.md). The editor never overwrites an existing file here.
- **Keep project open** leaves everything as it is.
- **Close without saving** gives up the edits that were not written.

## Settings came back as defaults

The editor says "Your saved settings could not be read, so the defaults are in use. A copy of the old file is kept in the settings folder."

The copy sits beside `settings.json`. Its name starts with `settings.json.unreadable-` and ends with `.bak`. The copy is made once and never replaced.

If the editor says your settings could not be saved, changes to preferences, recent projects and keys may be lost when it closes.

## The window is slow or drawing looks wrong

If the editor finds no working 3D graphics, it says "No working 3D graphics was found on this computer (neither Direct3D 12 nor OpenGL), so the editor draws in software and will be slow. A newer graphics driver may help."

- **Help** tab > **About** > **About** has a **Drawing** line. It names the graphics in use and begins "In software" when the editor draws in software.
- **Help** tab > **Settings** > **Preferences…** > **General** > **Low performance mode** has three choices: **Automatic**, **On** and **Off**. The mode limits drawing to 30 frames per second and disables animation. **Automatic** uses it for software drawing.
- On Windows you can set the environment variable `LLANDOWEDITOR_DRAW` before starting the editor. The value `opengl` makes it draw with OpenGL. The value `d3d12` keeps the usual Direct3D 12.

## A plugin or extension will not start

Open **Plugins** and select the item.

- **Checking…** means the plugin is still being checked. You can enable it when the check is done.
- **Refused** is followed by the reason.
- **Disabled** means it is installed but not enabled. Review its permissions and choose **Enable**.
- **Review changes** means the plugin changed. Review all permissions before you enable it again.
- For an extension, "Could not start" is followed by the reason. The editor runs without it.
- If your saved extension choices could not be read, the extension is disabled until you choose **Enable**.

## Starting from the command line

```
llandoweditor [file.bin | PROJECT.ltproj ...] [--new-project PROJECT.ltproj] [--size-mib N] [--no-vsync]
```

- Give one binary file, or one or more `.ltproj` project folders.
- A project file (`.ltpack`) given here is checked, imported into your projects folder and opened.
- `--new-project` needs a folder name that ends in `.ltproj`.
- `--size-mib` takes a number from 1 to 64.
- An option the editor does not know is refused with "unknown option" and the usage line.
- A `.ltplugin` file is refused here. Install it through **Plugins**.
