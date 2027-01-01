# Importing and sharing projects

This page covers bringing many files in at once, opening a ZIP, and sending a whole project as one file. Making a single project from one ECU file is in [Getting started](getting-started.md).

All the import commands are under **Import project…** on the **Projects** page of the Workspace.

## A folder of binaries

**Import project…** > **Folder of binaries…** turns a folder of ECU files into projects.

1. Choose the folder. The editor reads it and its subfolders. Nothing is written yet, and nothing is sent.
2. Read the plan. It shows which files become one project, which file is the **Original**, which are versions, and why.
3. Change the plan where it is wrong. For a file you can choose **Make this the Original**, **Make a project of its own**, **Move to** another project or **Leave out**. **Put back** undoes a **Leave out**.
4. Where the editor cannot tell which file is the Original, the row says **Original?**. Choose one. The other projects do not wait for it.
5. Press **Start**. A job window shows progress, **Stop** and a result for each project.

Files belong together when they have the same length and are in the same subfolder, have the same name with an addition such as "stage1" or ".ori", or have nearly the same content. Untick **Files in the same subfolder belong together** to sort by name and content only.

The projects go into a new folder in your projects folder, named after the folder you chose. Your files are only read. An existing project is never overwritten. WinOLS files in the folder are counted and left for the WinOLS folder import.

## WinOLS projects

WinOLS projects are converted by an online service, so they need a plugin or extension that offers this. See [Extensions, plugins and online services](extensions.md).

- **Import project…** > **WinOLS projects (.ols)…** imports the files you select, each as a project.
- **Import project…** > **WinOLS folder…** takes every `.ols` file in a folder and its subfolders. The projects go into matching folders in your projects folder.

Before anything leaves the computer, a screen shows how many files and how much data would be sent. Tick **I have the right to use and send these files** and press **Start**. **Cancel** sends nothing.

A file imported before is skipped. So is a second copy of the same file. Run the same folder again to send only what is missing.

The **WinOLS import** window shows the run. You can go on working, and closing the window does not stop the import. When the run ends, the window lists every file with its result. **Copy results** and **Save results…** keep the list. **Retry** sends only the files that failed. **Open the folder of new projects** shows what was made. Closing the program during an import asks first.

## A ZIP

Drop a ZIP on the program, or choose it where you would choose an ECU file. You do not have to unpack it first. The **Open a ZIP** window lists what is inside.

- A project in the ZIP opens as a new copy in your projects folder.
- Binaries and other files can be imported one at a time, or several together.

A ZIP that is protected by a password, damaged or unsafe is refused, with the reason. A ZIP inside a ZIP is not opened.

## Send a project as one file

To give a whole project to someone, or to keep a copy, save it as one `.ltpack` file.

1. In a hex window choose **Project** tab > **Files** > **Save as one file…**. In the project list, right-click the project and choose **Save project as one file…**.
2. Read the form. The file holds the whole project, including client and vehicle details and notes.
3. Under **What goes in**, untick the linked files and saved versions you do not want to send.
4. Press **Save as…** and choose a place outside the project.

Your project is not changed. Edits that are not saved as a version go in as they are.

To open such a file, drop it on the program, or choose **Import project…** > **Project file (.ltpack)…**. The editor checks every file in it, copies the project into your projects folder under a free name and opens it. A file that is damaged, was changed, or was saved by a newer LlandowEditor is refused with the reason, and nothing is imported.

## A warning about bad reads

When you read in a binary, the editor warns if the file looks like a bad read: nearly all one value, repeated blocks, or signs of a stuck address or data line. The warning appears on the **New project** form, when you import a file as a version, and in the **Overview** window. It is only a warning. Some ECUs store two copies on purpose.

## The sample project

The Welcome screen has **Open a sample project**. It makes a small project with maps and two versions, so you can try the editor without a file of your own. Its values are made up and are for no vehicle.
