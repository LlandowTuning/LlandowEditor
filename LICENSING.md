# Licensing

LlandowEditor is free and open-source software. Copyright © Llandow Tuning.

This page explains, in plain words, what you may do with it. Where it and the
licence differ, the licence wins.

The [GNU Affero General Public License, version 3 only](LICENSE) (AGPL-3.0-only)
covers this repository except where indicated below. You may use the editor
for any purpose, including paid work. You may change it and give away or sell
copies. Recipients may share it in turn.

## Plugins can be closed source

**You may write and sell a plugin without publishing its source.** The editor
must load it through the documented WebAssembly plugin interface. Your plugin
must communicate with the editor only through that interface and contain no
AGPL-covered editor code. You can include the MIT-licensed `le-ext-sdk` and
its examples under their [MIT terms](crates/le-ext-sdk/LICENSE).

The [plugin exception](PLUGIN-EXCEPTION.md) applies even if you ship a
qualifying plugin and the editor in one installer. It covers the plugin alone.
Changes to the editor, including its plugin loader, remain under the AGPL.

## Distributing, modifying or repackaging the editor

**The whole program must stay open source.** If you distribute LlandowEditor,
including a renamed, modified or repackaged version, you must make the complete
source for that version available to every recipient under the AGPL. Keep the
licence and required notices, identify and date your changes, and preserve
recipients' rights to modify and redistribute the work.

For example, if you copy the map handling code from `le-core` into your own
application and distribute the combined program, **your entire application
must be licensed under the AGPL**. You must provide its full source, including
your own user interface and the modules you added. Splitting the program
across libraries, repositories or downloads does not change that obligation.

If a dependency forms part of that program and its terms prevent you from
providing the required source, you cannot distribute the combined program
under the AGPL. Separate, independent programs can keep their own licences
when you simply package them together. See [AGPL sections 4–6 and 12](LICENSE).

## What source to provide and to whom

- **Complete source** means the editable source for the exact version you
  supply. Include every integrated module, the source for libraries the program
  is specifically designed to require, interface definitions and the scripts
  needed to build, install, run and modify it. A patch alone or a link to the
  original editor cannot supply the full source of a modified build. Section 1
  defines “Corresponding Source” and excludes system libraries and some
  general-purpose tools.
- **Public downloads.** Publish the complete matching source alongside the
  binary at no extra charge. If you host the source elsewhere, give clear
  directions beside the download and provide equivalent access. Section 6
  describes other ways to distribute binaries and provide source.
- **Network use.** If people interact with your modified version remotely,
  you must prominently offer every such user a free download of its complete
  source, even if they never receive a copy of the program (section 13).
- **Private use.** You can make changes for your own use without publishing
  them. If you distribute only to specific recipients or run a modified version
  for specific network users, the source obligations above apply to those
  people. The AGPL has no general requirement to post every change publicly.

**No warranty.** LlandowEditor edits ECU calibration data. It is provided as
is. You are responsible for what you write to a vehicle.

## Using the LlandowEditor name

You may build your own version, for example one made for a single ECU type,
and use the LlandowEditor name, logos and icons in it. Every version must keep
its About box showing "Based on LlandowEditor by Llandow Tuning —
https://tuning.wales", and a modified version must not claim to be the
official release. The attribution terms are set out under section 7 of the AGPL in
[NAME-AND-ATTRIBUTION.md](NAME-AND-ATTRIBUTION.md).

Check [llandoweditor.tuning.wales](https://llandoweditor.tuning.wales) for the
latest official release.

## What is not covered by the AGPL

- `crates/le-ext-sdk` (the plugin SDK and its examples) is under the MIT
  License; see [crates/le-ext-sdk/LICENSE](crates/le-ext-sdk/LICENSE).
- Third-party components keep their own licences. Their notices are shown in
  the app under Help > About > Licence and in the files shipped with them (for
  example `packaging/fonts/lt-icons-LICENSE.txt`).

## The file format specifications

The folder `spec/` holds the specifications of the `.ltdef` and `.ltproj` file
formats. It is licensed separately from the code: the specification text under
Creative Commons Attribution 4.0 and the JSON Schemas, examples and tools under
the MIT License. Reading or writing files in these formats needs no licence, and
the AGPL does not apply to such files. See [spec/LICENSE.md](spec/LICENSE.md).

## Contributing

Contributions are welcome under the terms in [CONTRIBUTING.md](CONTRIBUTING.md).
