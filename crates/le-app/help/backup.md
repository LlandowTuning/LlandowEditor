# Backup and upkeep

This page covers keeping a copy of the whole projects folder on another disk, restoring from it, running checks over many projects at once, and taking your settings to another computer.

## Set up a backup

Open the **Settings** page of the Workspace and choose **Backup**. **Backup…** on the **Projects** toolbar goes to the same page.

1. Under **Backup folder** press **Choose…** and pick a folder on another disk or a network share.
2. Under **Schedule**, choose when to back up: **Only when I ask**, **When the editor closes**, **Every day** or **Every week**.
3. Choose **Keep replaced and deleted files for**: **30 days**, **90 days**, **One year** or **Always**.

**Status** says when the last backup ran and what it holds.

## Back up now

Press **Back up now**. A backup copies only what changed since the last one. A file you replaced or deleted is not lost from the backup: the older copy moves to the backup's history and stays there for as long as you chose.

You can stop a backup. What was copied until then is kept, and the next backup goes on from there.

If a run would move more than half of the backup to its history, the editor asks first. This protects you when the projects folder is empty or the wrong one.

If the backup folder is on a disk that is not connected, connect it and press **Back up now**. The **Projects** page tells you when the last good backup is old.

## Check the backup

**Check the backup** reads every file in the backup and compares it with the SHA-256 written down when it was copied. It lists what is damaged or missing. The next backup copies those files again.

## Restore

Press **Restore…**. The **Restore from a backup** window opens.

1. Under **Backup**, check the folder, or press **Choose the backup…**.
2. Under **What to restore**, choose everything, or **Only the projects I tick**.
3. Under **Where to**, choose **A new folder** or **Into my projects folder**.
4. Press **Restore**.

A restore never replaces or deletes anything where it writes. A new folder is the safe choice: your projects folder is not touched. Into your projects folder, a project that is already there is kept and the restored copy gets another name.

To work with projects restored into a new folder, choose that folder under **Projects folder** in the settings.

## Update projects

**Update projects…** on the **Projects** toolbar runs upkeep jobs over every listed project in one pass. Under the results of **Search versions…** the same button works on the ticked projects.

| Job | What it does |
|---|---|
| **Check the files** | Reads only. Checks that each project opens and that every saved version and linked file is intact. |
| **Verify checksums** | Reads only. Runs the built-in checksum methods on every saved version that has checksum blocks. Corrects nothing. |
| **Refresh list details** | Writes again the details the project list shows, where they are missing or out of date. |
| **Move to the current format** | Writes files saved by an older LlandowEditor in the current format. The old files are copied to the project's backups folder first. |
| **Tidy vehicle fields** | Removes stray spaces. Fills an empty vehicle or engine field from other listed projects with the same full VIN, when they agree. |

1. Tick the jobs you want.
2. Press **Preview**. It reads the projects and changes nothing. For each project it says what each job would do, or why the project is skipped.
3. Untick any project you want left alone.
4. Press **Start**.

A project that is open, read-only or changed since the preview is skipped with the reason. It is never forced. When the run ends, **Copy results** and **Save results…** keep the list.

## Take your settings to another computer

Open the settings and choose **General**. Under **Export and import**:

- **Export settings…** saves your preferences, shortcuts and colours to a file.
- **Import settings…** reads such a file. It shows what would change and asks before changing anything.

Folders, recent projects, the proxy, reporting choices and your account stay on each computer and are never in the file. Before an import the editor keeps your settings as they were in a backup file and says where it is.

For where the settings are kept, see [Updates and privacy](updates.md).
