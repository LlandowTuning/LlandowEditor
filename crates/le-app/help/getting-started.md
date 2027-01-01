# Getting started

This page takes you from a fresh installation to your first project: the Workspace window, the projects folder, making and opening a project, and the settings worth knowing.

## The Workspace window

The program starts in the **LlandowEditor Workspace** window. It has five pages:

| Page | What it is for |
|---|---|
| **Projects** | The list of all your projects. Make, import, open and delete projects here. |
| **Open projects** | The projects and hex windows that are open now. |
| **Plugins** | Plugins and online services. See [Extensions, plugins and online services](extensions.md). |
| **Settings** | The program settings. Changes are saved automatically. |
| **Help** | Help pages, the Welcome screen, feedback and **Exit LlandowEditor**. |

On the first start a **Welcome** card covers the window. **Open a sample project** on it makes a small project with made-up maps and two versions, so you can try the editor without a file of your own. Press **Continue** to close the card. Tick **Don’t show again** to keep it away at later starts. To see it again, go to the **Help** page and press **Welcome screen**.

## Choose the projects folder

All projects live in one projects folder. Until you choose it, the **Projects** page shows the button **Choose projects folder…**. Press it and pick a folder. Every project folder under it is listed.

To change the folder later, go to **Settings** > **Projects folder** > **Choose…**, or click the folder chip on the **Projects** toolbar.

## Make your first project

1. On the **Projects** page press **New project…**.
2. Choose the ECU file.
3. The **New project** form opens. Check **Project name** and fill in what you know about the vehicle, engine and ECU.
4. Press **Create**.

The program makes the project folder inside the projects folder and opens the project. It does not ask where to save.

These file types are read without any plugin: `bin`, `ori`, `mod`, `rom`, `img`, `hex`, `ihex`, `s19`, `s28`, `s37`, `srec`, `mot` and `hexdump`.

You can also drop an ECU file on the program to start a new project from it. More ways to make a project are in [Projects and versions](projects.md). For a whole folder of files, a ZIP or a project sent to you as one file, see [Importing and sharing projects](import.md).

## Open a project

On the **Projects** page, double-click a project, or select it and press Enter, or press **Open** in the details pane on the right. The **Recent projects** menu on the toolbar lists the projects you opened last.

If the project is already open, its window comes to the front.

## The hex window

Each project opens in its own hex window. It shows the bytes of the file and has a ribbon with these tabs:

| Tab | What is on it |
|---|---|
| **Project** | Properties, import and export of files, versions, checksums and reviews. |
| **Hex view** | How the bytes are shown. See [The hex view](hex-view.md). |
| **Maps** | See [Finding and defining maps](maps.md). |
| **Compare** | See [Compare and import of changes](compare.md). |
| **Plugins** | Installed plugins and their commands. |
| **Plugin tools** | Shown only when a plugin supplies tools. |
| **Help** | Help pages, settings, about and feedback. |

The **Workspace** button in the title bar of a hex window takes you back to the Workspace. The hex window stays open.

## Your edits are kept

Edits are written to disk with the project as you work. There is no command you must use to keep them. When a state of the file is worth keeping under a name, press {key:save-version} or use **Project** tab > **Versions** > **Save version**. This makes a new named version and leaves the earlier one unchanged. See [Projects and versions](projects.md).

## Settings worth knowing

All of these are on the **Settings** page of the Workspace.

- **General** > **Startup** > **Reopen the last project on startup**: the program opens your last project where you left it.
- **General**: the theme, which is **Light**, **Dark** or **High contrast**.
- **General** > **Display** > **Text size**: from 9 to 24 points.
- **General** > **Display** > **Low performance mode**: limits drawing to 30 frames per second and turns animation off. Use it on a slow computer.
- **General** > **Network**: the proxy for the update check. See [Updates and privacy](updates.md).
- **General** > **Export file name**: how **Export file** names its file. See [Exports and reports](exports.md).
- **Projects folder** > **Definitions folder**: a folder of your own definition files. See [Finding and defining maps](maps.md).
- **Project fields**: fields of your own for every project. See [Projects and versions](projects.md).
- **Backup**: a copy of the whole projects folder on another disk. See [Backup and upkeep](backup.md).
- **Colours**: the colours of the hex view, the 2D view and map cells. **Sets for colour-blind users** offers **Red-green** and **Blue-yellow**: their value colours run from dark to light, so they differ in lightness as well as in hue.
- **Keys**: press **Change** beside a command, then press the new key. **Reset** gives one command its usual key again. **Reset all keys** does this for every command.

To use the same settings on another computer, see [Backup and upkeep](backup.md).

## Help and keys

Press {key:help} to open Help at the page for the window in front. Press it again while the Help window is in front to close it.

You can also open Help in these ways:

- In a hex window: **Help** tab > **Help** > **Help pages**.
- In the Workspace: the **Help** page > **Help pages**.
- In the command palette, which {key:palette} opens: **Help: Help pages**.

The box at the top of the Help window searches all pages for whole words.

Press {key:shortcuts} to open the **Keyboard shortcuts** list. It has a filter box. The Help window has a **Keyboard shortcuts** button too. Keys are changed on the **Keys** page of the settings.

After an update the editor says which version it is now. **Help** tab > **About** > **What's new** shows what changed in each released version.

Help works with no connection. More guides are on the website, [llandoweditor.tuning.wales](https://llandoweditor.tuning.wales).
