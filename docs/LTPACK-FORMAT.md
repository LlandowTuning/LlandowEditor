# A project as one file (`.ltpack`): editor notes

The format is specified in [spec/ltpack/LTPACK.md](../spec/ltpack/LTPACK.md) (JSON Schema of the manifest in
`spec/ltpack/schema/`, an example manifest in `spec/ltpack/examples/`, licence in `spec/LICENSE.md`). This
page holds only what is about LlandowEditor itself: how it writes, reads and offers the format.
When this page and the specification differ, the specification is right.

Code: `crates/le-core/src/project/ltpack.rs` is the format without the ZIP (the manifest, `stage` to make
the copy that is packed, `check` to judge an unpacked pack). `crates/le-app/src/project/ltpack.rs` is the
form and the two pieces of work away from the screen; `ltpack/zip_write.rs` writes the ZIP. A pack is
unpacked by the reader of any ZIP the user opens (`project/zip_open/archive.rs`), so its limits
(`le-core/src/limits.rs`, the `MAX_ZIP_` constants) are the limits of a pack, and the writer refuses a
project that would break one.

The pack format number is `ltpack::FORMAT_VERSION` (1). A pack with a larger number is refused before the
rest of its manifest is read. The manifest is read with unknown keys refused, so a new key needs a new number.

## Saving

**Project > Files > Save as one file…**, and **Save project as one file…** on the right-click menu of a
project in the library. A form says that the file holds the whole project, client and vehicle details
and notes included, and lets the user leave out the linked files and untick saved versions. Everything
is in by default.

The project is only read. It is copied into a temporary folder, and what was left out is taken out of
the copy with the project's own `remove_attachment` and `delete_version`, so the copy is a whole project.
The copy is opened and every version is rebuilt and checked (`verify_versions`) before anything is
written. The ZIP goes to a temporary file beside the chosen name, is flushed, and is renamed into place.

These always go in, because `delete_version` refuses them: the first import, the version marked Original,
a version a working copy sits on, and a version a power run is linked to. A version a data log was
recorded against can be left out only together with the linked files.

A project open for writing in this window is saved from the files on disk after its edits are flushed;
the edits not saved as a version go in with the journal. A project that another window or another
LlandowEditor has open for writing is refused: its newest edits are in that program's memory, and a pack
without them would not say so. Save it from the window that has it open.

## Opening

A `.ltpack` dropped on a window, chosen under **Import project… > Project file (.ltpack)…** in the library
or in the New project file window, or named on the command line. It is unpacked into a temporary folder
and checked there (`ltpack::check`); only a pack that passes is copied into the projects folder, with
`import_project`, under a free name, and opened. A pack that fails leaves nothing in the projects folder.
When the sender left something out, a note says how much before the project opens.

Opening a pack by double-click needs the file type to be registered with the system, which the installer
does not do yet.
