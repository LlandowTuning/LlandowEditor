# Security policy

## Reporting a vulnerability

Please report security problems **privately**, not in a public issue.

- Contact: TODO(owner): set a security contact (for example a security mailbox,
  or GitHub private vulnerability reporting for this repository) before
  publishing.

Say which version or commit you used, what you did and what happened. If a
particular file triggers it, describe the file; please do not attach customer
files or real firmware. We aim to acknowledge a report within a week.

## Supported versions

LlandowEditor is pre-release. Only the latest commit on the default branch is
supported; fixes are not backported.

## What is in scope

LlandowEditor opens files from other people, so these matter most:

- **File parsers.** `.ltproj` project folders, `.ltdef` definition files,
  Intel HEX and Motorola S-record files, WinOLS CSV map lists, and the editor's
  own pack and settings files: a crafted file that crashes the program, uses
  unbounded memory or time, or writes outside the project.
- **The plugin sandbox.** A WebAssembly plugin getting any access it was not
  granted (files, other plugins, a network host it did not declare and the user did not accept), escaping its memory, time or output
  limits, or changing data without the user applying a proposal.
- **Path handling.** Names in project or definition files that reach outside the
  project folder (traversal, absolute paths, device names, links), and linked
  files that are opened or run.

This policy excludes problems that require granting an already-malicious
plugin every capability, damage from a calibration the user chose to write to
a vehicle, and issues in services or software outside this repository.

The network is the one place a plugin can reach outside the editor, so it is held
to rules the host checks itself: HTTPS only, port 443, exact hosts the user accepted
at the grant, no redirects, certificates always verified, only public addresses
(a declared name cannot be turned into this computer or the local network), and
size, count and time limits (docs/PLUGINS.md, "The network"). A way around any of
them is in scope. So is an extension that starts, or uses the serial number or
machine identifier, without the user having accepted what it declares.

## What the specifications say

Each format specification has a security section describing what a reader must
check: [spec/ltdef/LTDEF.md](spec/ltdef/LTDEF.md) (section 19) and
[spec/ltproj/LTPROJ.md](spec/ltproj/LTPROJ.md) (section 20). The plugin limits
are in [docs/PLUGINS.md](docs/PLUGINS.md).
