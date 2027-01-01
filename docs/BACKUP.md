# Back up and restore the projects folder

LlandowEditor can keep a copy of your whole projects folder in a second folder, meant to be on another disk or a network share. The copy is a plain folder tree: you can open it with the file manager and copy a project out of it without the editor.

Open **Settings**, then **Backup**. The same page opens from the **Backup…** button above the project list and from **Back up the projects folder** in the command palette.

## Set it up

1. Under **Backup folder**, choose **Choose…** and pick a folder. Use a new or empty folder, or one that already holds a LlandowEditor backup. A folder with other files in it is refused, and so is the projects folder itself or any folder inside it.
2. Under **Schedule**, choose when to back up: **Only when I ask**, **When the editor closes**, **Every day** or **Every week**.
3. Choose how long the backup keeps files that were replaced or deleted: 30 days, 90 days, one year or always.

The editor stores no password. If the folder is on a network share, connect the share in Windows first.

## Back up

**Back up now** starts a backup at once. It runs in the background and you can go on editing. The page shows how far it is, and **Cancel** stops it after the file in hand. Whatever was copied until then is kept, and the next backup goes on from there.

Only files that are new or changed are copied. Each copied file is read back from the backup folder and compared with what was read from your projects folder. When the backup has finished, **Status** shows it, for example `Last backup: 2026-12-31 10:15 UTC, 42 projects, 1630 files, checked.`

A project that is open, or being saved at that moment, is copied as it stood at one moment. If it keeps changing while it is read, the backup tries it again at the end. If it still cannot be copied, the report names it, and the backup keeps the copy it already had. Nothing is left out without being named.

A daily or weekly backup starts by itself while the editor is open, a minute or two after it has started, and again when the editor closes if one is still due. With **When the editor closes**, a backup runs each time you exit. The editor then shows that it is backing up and closes when that has finished. **Stop and close** stops the backup and closes; **Keep working** leaves the editor open. If that backup could not finish, the editor says why and asks whether to close anyway. A backup that is refused for the same reason again within a day, as when the backup disk stays disconnected, does not stop the close a second time: the reason stays under **Status**. The same wait is shown when you exit while a backup, a check or a restore that you started is still running. Before a backup at closing starts, the editor writes the pending edits of every open project, so the backup has them. What you decide in a question the close asks afterwards is in the next backup. The wait at closing is part of the workspace: with the workspace turned off, no backup runs as the editor closes, and a daily or weekly one runs only while the editor is open. There is no system service or scheduled task: nothing runs while the editor is closed.

If backups are on and the last good one is clearly too old, **Status** says so, and the editor says so once after it starts. That is more than 3 days for a daily backup, more than 14 days for a weekly one, and more than 7 days for one at every close.

## Check the backup

**Check the backup** reads every file in the backup and compares it with the SHA-256 that was written down when it was copied. The result is shown and kept under **Status**. A file that is damaged or missing is named. The next backup copies it again; a damaged copy is moved to the backup's history, not thrown away. Until then the Restore window names the project as not whole.

## Restore

**Restore…** opens the restore window.

1. Choose the backup folder, if it is not the one in the settings. The window shows what the backup holds.
2. Choose **Everything**, or **Only the projects I tick**.
3. Choose where to:
   - **A new folder** is the usual choice. The folder must be new or empty. Afterwards, choose it under **Projects folder** to work with the restored projects.
   - **Into my projects folder** restores into the folder in use, and asks once more before it starts.

A restore never replaces or deletes anything. Where a project of the same name is already there, it is kept as it is, and the restored copy is put beside it as `name (restored 2026-12-31).ltproj`. You then have both and can delete the one you do not want. Every restored file is compared with its SHA-256 from the backup. A file that is damaged in the backup is left out and named.

A restore brings back the projects as they were at the last backup. Older copies of single files are in the backup's history (see below) and can be copied out by hand.

## What a backup folder looks like

```text
E:\LlandowEditor backup\
  llandoweditor-backup.json      the marker: this folder is a LlandowEditor backup
  manifest.json                  every file in the backup with its size and SHA-256
  current\                       the copy of your projects folder
    .llandow-clients.json
    Hughes\
      Golf GTI.ltproj\
        project.json
        working\
        ...
    Deleted projects\
      ...
  history\
    2026-12-31T101500Z\          what the backup of that time replaced or found deleted
      Hughes\
        Golf GTI.ltproj\
          project.json           this file as it was before that backup
  incoming\                      files on their way into current\; empty between backups
  in-use.lock                    held while a backup, a check or a restore uses the folder
```

`current\` has the same folders and files as your projects folder. To take a project out without the editor, copy its `.ltproj` folder from `current\` to where you want it.

Not copied:

- each project's `.lteditor` folder. It holds only what the editor can make again.
- leftover temporary files of an interrupted save, and a folder named `.name.restoring-…` that an interrupted restore left behind.
- links and junctions. They are not followed, and the report names them.

After a crash or a power cut, `incoming\` may hold files ending in `.part`. They are unfinished copies. The next backup removes the ones it made itself, and you may delete them.

If a backup is cut off while it replaces the files of a project, the backup's copy of that project can mix old and new files until the next backup finishes it. The report says so, and the Restore window names such a project as not whole. The replaced files are in the backup's history.

## History, and when anything is deleted

A backup never overwrites a file in the backup folder. When a file has changed in your projects folder, the earlier copy is first moved from `current\` to `history\<time of that backup>\`, under the same path. When a file or a project is gone from your projects folder, its copy is moved to history in the same way. So a project you deleted by mistake is still in the backup's history.

A file or project counts as gone only when the projects folder could be read to the end and has no such name. A name that was listed and then could not be found, as when a disk or share drops out during a backup, is reported, and its copy stays where it is.

The only thing the backup ever deletes is old history. All of these must hold:

- A backup has just finished without being stopped, and the time to keep history is not **Always**.
- The clock agrees with the backup before this one: it is not earlier than that backup, and not further on than the time to keep history. Otherwise nothing is cleared in this backup, and the next one clears. A computer with a wrong date therefore does not clear the history in one go.
- The folder carries the marker file `llandoweditor-backup.json`, and its `manifest.json` could be read and belongs to that marker.
- The history folder is listed in the manifest and belongs to a backup that started longer ago than the time you chose.
- Only the files the manifest lists for that history folder are deleted. A file you put there yourself is left alone, and so is the folder that holds it.
- A link or junction is never followed and never deleted through. A listed file that can only be reached through one is left alone and named.

Nothing outside the backup folder is ever deleted, and nothing in `current\`.

If `manifest.json` is lost or cannot be read, the next backup makes a new one by comparing every file. History folders from before are then no longer listed, so they are never deleted automatically. You can delete them by hand.

## What a backup refuses

- A backup folder that is the projects folder, lies inside it, or contains it.
- A folder that holds other files and no marker.
- A folder that is missing, or that holds a different backup than the last time. This is what you see when the backup disk is not connected, or another disk has its letter. Choose the folder again on the **Backup** page if you mean to use a different one.
- A projects folder that suddenly holds no files while the backup holds some. This protects the backup when the projects folder is on a disk that is not connected.
- A backup folder that another backup, check or restore is using.

A backup asks first, and changes nothing until you answer, in two cases:

- The projects folder is not the one the backup was made from, for example on a new computer.
- More than half of the files in the backup are no longer in the projects folder.

In both, a backup would move what is missing to the backup's history, where Restore does not offer it and where it is cleared after the time you chose. If the projects are missing by mistake, use **Restore…** first. If it is what you mean, choose **Move them to history and back up** on the **Backup** page. A backup that starts by itself or at closing never does this.

## Limits

- On a backup disk that does not tell `Map.bin` from `map.bin` (Windows disks, most USB sticks), two files in one folder whose names differ only by case cannot both be kept: each backup replaces one with the other and moves the earlier one to history. This only happens when the projects folder is on a disk that does tell them apart.

- The copy is not compressed and not encrypted. Anyone who can read the backup folder can read your projects.
- There is no upload to a cloud service. A folder that a sync program uploads can be used as the backup folder.
- Restore does not offer the older copies in `history\`. Copy those by hand.

## Settings

The choices are kept in the editor's `settings.json` under `backup`: `folder`, `when` (`off`, `onClose`, `daily`, `weekly`), `keepDays` (0 keeps everything), and what is known of the last backup and the last check. If this part of the file cannot be read, backups are off until you set them up again.
