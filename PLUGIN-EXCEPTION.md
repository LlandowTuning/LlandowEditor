# LlandowEditor Plugin Exception

Additional permission under section 7 of the GNU Affero General Public License,
version 3

Copyright © Llandow Tuning

LlandowEditor is licensed under the GNU Affero General Public License,
version 3 (the "AGPL"). As the copyright holder, Llandow Tuning gives you the
following additional permission.

## Definitions

- **"The Program"** means LlandowEditor: the code in this repository that is
  covered by the AGPL.
- **"The Plugin Interface"** means the extension interface by which the Program
  loads WebAssembly plugin modules and exchanges data with them through the
  host functions it exposes, as documented in SPEC3 Appendix B and implemented
  by the `le-ext-sdk` crate, including any later version of that interface
  Llandow Tuning publishes.
- **"A Plugin"** means a work that is loaded by the Program through the Plugin
  Interface, communicates with the Program only through the Plugin Interface,
  and contains no part of the Program other than the `le-ext-sdk` crate (which
  is separately licensed under the MIT License).

## Permission

1. You may create, use, and convey a Plugin under terms of your choice,
   including closed-source and paid terms. A Plugin is not a work based on the
   Program merely because it is written for, loaded by, or communicates with the
   Program through the Plugin Interface, and the AGPL does not require you to
   release its source code.
2. You may convey the Program together with one or more Plugins, for example
   in one installer or download. The Program, and any modified version of it,
   remains covered by the AGPL in full; this permission applies to the
   Plugins only.

## Limits

This permission does not apply to:

- any modification of the Program itself, including changes to the Plugin
  Interface or to how the Program loads plugins; such changes are covered by
  the AGPL in full;
- a work that copies code from the Program other than the `le-ext-sdk` crate;
- a work that interacts with the Program by any means other than the Plugin
  Interface, such as linking against the Program's crates or patching its
  memory.

A Plugin may say that it is "for LlandowEditor", but must not suggest that it
is made or endorsed by Llandow Tuning unless it is; see
[NAME-AND-ATTRIBUTION.md](NAME-AND-ATTRIBUTION.md).

If you modify the Program, you may extend this permission to your version, but
you are not obliged to; if you do not wish to, delete this permission from your
version.
