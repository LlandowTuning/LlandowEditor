# Extensions, plugins and online services

This page says what the editor does on its own, and what plugins, extensions and an account add.

## What works with nothing added

With no plugin, no extension and no connection the editor still does this:

- It reads raw images (`.bin`, `.ori`, `.mod`, `.rom`, `.img`), Intel HEX and Motorola S-record files itself.
- It reads LTDef definition files on this computer.
- **Project** tab > **Integrity** > **Saved DTC table** shows codes already saved for the image.
- **About** and **Licence** are built in.

Other file types need a converter from a plugin or extension. With no identification service the editor says "No ECU identification service is in use. Fill in the ECU tab by hand."

## Plugins

A plugin is a package file of type `.ltplugin`. It can only do what its permission list says, and only after you enable it.

### Open the Plugins window

- In the **LlandowEditor Workspace** window, choose the **Plugins** page.
- In an editor, **Help** tab > **Settings** > **Plugins…**.
- In an editor that was not opened from the Workspace, **Plugins** tab > **Manage** > **Manage plugins**.

Each entry under **Installed plugins** shows a status such as **Ready**, **Disabled**, **Sign in required** or **Refused**.

### Install a plugin

1. Choose **Install package…** and pick the `.ltplugin` file.
2. The editor checks the package. No plugin code runs during the check.
3. The **Review plugin** dialog shows the name, version, author, **Permissions when enabled**, **What the plugin can do** and **Package details**.
4. Choose **Install**, or **Replace** when an older version is installed. **Cancel** leaves everything as it was.

Installing does not enable the plugin. The dialog says "Installation adds this plugin to your library. You choose whether to enable it."

### Enable, disable and remove

Select the plugin. Under **Required permissions** read the list, then choose **Enable**. One click accepts the whole list. The permissions are written in plain words, for example "Read the bytes of the open file and of its original" and "Connect to the hosts it lists, over HTTPS". A plugin that uses the network names its hosts and may connect to no other address.

**Disable** stops future calls. If a plugin file changes, the editor asks you to review all permissions before you enable it again.

**Remove package…** opens **Remove plugin**. Choose **Remove**. Settings and account information are kept.

### Account, settings and commands

- **Account** has **Sign in…** and **Sign out**. What you type is given to the plugin once and not kept. The session is kept in the credential store of your operating system.
- **Settings** has **Configure…** and **Save settings**. **Forget settings** removes every setting and the sign-in after you confirm.
- **Commands**: pick a command, choose **Whole file** or **Selection**, then **Run**. **Stop** ends a running command.

Nothing changes until you accept it. **Review proposed changes** shows what the plugin proposes. **Apply edit** applies it as one step that {key:undo} takes back. **Reject** discards it. In a read-only project nothing is applied.

### Plugins folder and Providers

**Plugins folder** shows where plugins are kept and has **Change folder…**. **Rescan** reads the folder again. **Providers** lists every service the editor can use and whether it is ready.

## Extensions

An extension is added to the editor from outside. The editor program itself contains none.

Before an extension starts, the **Review extension** dialog shows its name, version, publisher and **Permissions & data use**. You have three choices:

| Choice | What happens |
|---|---|
| **Enable** | Allows all listed permissions and starts the extension. |
| **Disable** | Keeps it off until you enable it in **Plugins**. |
| **Not now** | Asks again the next time the editor starts. |

Only one extension runs at a time.

To turn a running extension off, select it in **Plugins** and choose **Disable**, then restart the editor.

## Tools that need an account extension

These appear only when an account extension offers online tools:

- **Other projects** tab > **Open container…**
- **Project** tab > **Integrity** > **DTC tables…**

Without a signed-in account they say "Connect an account to use this."

**Maps** tab > **Import** > **Find maps** uses all enabled providers. Online providers receive the full working image.

## Identify locally

**Plugins** tab > **Current file** > **Identify locally** asks installed local identifiers about the original file. It is available in a writable project when such an identifier is installed.

## Agent (MCP)

**Plugins** tab > **Current file** > **Agent (MCP)** lets an MCP client on this computer read the maps, ECU details and selection of the working copy. Your client may send that information on to its provider.

1. Choose **Start read-only**. Access is off until you do. The editor listens on this computer only.
2. Choose **Copy MCP config** and paste it into your MCP client. It holds a temporary access token, so keep it private.
3. To let the client propose edits, tick **Allow reviewed edits**.
4. Each proposal waits in the window. **Approve preview** lets the client apply that exact preview once, as one undo step. **Discard preview** withdraws it.

Checksums stay unchecked after such an edit. See [Checksums](checksums.md).

**Stop** ends access. Closing the window does not. Access also ends when you change version, close the project or lock the editor.

## Analyser and data logs

**Maps** tab > **Data** has **Analyser** and **Data logs…**. Llandow Analyser is a separate program that must sit beside the editor. If it is missing, the editor says it could not start it and asks you to install it there.
