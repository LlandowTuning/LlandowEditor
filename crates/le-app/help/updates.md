# Updates and privacy

This page says how the editor keeps itself up to date, what it can send and when, and where it keeps your settings.

## The update check

A release build checks for updates every time it starts. No setting turns this off.

Updates are downloaded from the update site only, [llandoweditor.tuning.wales](https://llandoweditor.tuning.wales). The check only fetches files. Each download is checked against a signed release list. If the signature or the file does not match, nothing is installed.

### Where to see the result

Open **Help** tab > **Settings** > **Preferences…**, or the **Settings** page of the **LlandowEditor Workspace** window. On the **General** page, under **Startup**, one line of text says what the check found, for example that no newer release exists for this installation. It is a status line, not a switch.

### Behind a proxy

On the **General** page, under **Network**, choose how the update check reaches the update site:

- **Use the system setting** reads the `HTTPS_PROXY` and `NO_PROXY` variables, then on Windows the proxy server and its exceptions in the Windows proxy settings. This is the usual choice.
- **No proxy** always connects directly.
- **This proxy:** takes one address, written as `http://host:port`.

**Test** asks the update site for its list of releases, as the update check does, and says what happened.

Only an HTTP proxy can be used. HTTPS and SOCKS proxies, proxies that need a sign-in, proxy scripts and automatic detection are not supported. No user name or password is kept. The reports you choose to send use the same proxy. Plugins and extensions make their own connections and do not use it.

### With no connection

The editor opens as it is and tries again at the next start.

### How the editor is updated

| Kind of copy | What happens |
|---|---|
| A portable copy | The new version is downloaded and installed before the editor opens. If that fails, the editor says so and does not open. You can then download it from the update site. |
| An installed copy | The status line says the new version installs when you close the editor, or that it is installed and you should restart. |
| A Linux system package | The editor asks you to use the system package manager. |

On 64-bit Windows the editor installs itself for your Windows account, with Start menu and desktop shortcuts. Removing it asks first and keeps your projects and settings.

### After an update

The editor says which version it is now. **Help** tab > **About** > **What's new** shows what changed in each released version. It can be read with no connection.

### Plugin updates

Installed plugins are updated in the same check. An updated plugin is not enabled: review its permissions in **Plugins** and choose **Enable**. See [Extensions, plugins and online services](extensions.md).

## What leaves this computer

**Help** tab > **About** > **What leaves this computer** lists every case in which the editor contacts a server or passes your data to an extension or a plugin: the update check at start, sign-in and online services, feedback, crash reports, usage counts and plugins. For each one it says what is sent, when, and how to switch it off. You can also open it from the **Permissions** section of an extension in **Plugins** and from the **Send feedback** window.

## Crash reports

If the editor stopped because of an error, the next start shows **LlandowEditor hit an error**. If it did not close normally, it shows **LlandowEditor closed unexpectedly**. You can ignore the second one if you shut the computer down or ended the program yourself.

The dialog says what a report holds: the error, where it occurred, the build and your operating system. It never includes your files or map data. Error text may contain local paths. The report carries a crash identifier for this computer. No sign-in is needed.

- **What will be sent** shows the report itself.
- You can write what you were doing. This is optional.
- **Send report** sends it. With several waiting, the button is **Send all reports** with their number, and your answer applies to all.
- **Don't send** discards it.
- Tick **Always send crash reports without asking** to skip the question in future.

A report that cannot be sent stays on this computer and is tried again every minute while the editor is open.

## Send feedback

Open **Help** tab > **Feedback** > **Send feedback…**. In the Workspace window, the **Help** page has **Report a bug**, **Report a problem** and **Suggest a feature**.

Choose the kind of feedback, then fill in **Summary** and **Details**. **Send** needs a summary.

Feedback needs sign-in. Without it the report is saved and waits. A report includes the build, your operating system, whether a project is open and how long the program has run. It never includes your files or map data. **What will be sent** shows the exact report before you send it. **Your reports** lists what you have sent.

## The two optional ticks

The **Send feedback** window also holds the only two reporting options. Both are off until you tick them.

| Tick | What it does |
|---|---|
| **Share installation and app opening counts** | Counts the first use of each installed build and each time the program opens. It includes the build, the platform and a usage identifier. No account or project data. |
| **Send future crash reports automatically** | Sends crash reports without asking. They include error details, possible local paths and a crash identifier. |

Crash reports, feedback and usage counts each use a different identifier.

## What About shows

**Help** tab > **About** > **About** shows the version, **Publisher**, **Website**, **Latest release**, **Source code**, the **Serial number** with a **Copy** button, and **Drawing**. **Licence** holds the full licence text and the third-party notices. Both can be read with no connection.

## Where settings are kept

Preferences are saved automatically in the file `settings.json` in the per-user settings folder:

| System | Folder |
|---|---|
| Windows | The folder `LlandowEditor` in the roaming application data folder of your Windows account |
| macOS | `Library/Application Support/LlandowEditor` in your home folder |
| Linux | The folder `llandoweditor` in your configuration folder, normally `.config` in your home folder |

The same folder holds:

- `extensions.json`, your choices for extensions
- `plugins.json` and `plugin-grants.json`, the plugins folder choice and what you enabled
- the folder `plugins`, unless you chose another one
- the folder `reports`, with reports waiting to be sent
- `crash.log`, a record of each crash
- `project-fields.json`, the project fields you defined
- `checksum-profiles.json`, your checksum profiles
- `map-labels.json`, your naming rules and learned axes

To take your preferences, shortcuts and colours to another computer, see [Backup and upkeep](backup.md).

If a settings file cannot be read, the editor keeps a copy of it and starts with the defaults. See [Troubleshooting](troubleshooting.md).
