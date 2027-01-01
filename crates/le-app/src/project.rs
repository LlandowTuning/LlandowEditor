//! The project around the image: creating, opening, versions, notes, properties and file import.

pub(crate) mod chips;
pub(crate) mod definitions;
pub(crate) mod details;
pub(crate) mod drop_in;
pub(crate) mod export_name;
pub(crate) mod file_hints;
pub(crate) mod formats_io;
/// Project browser actions, identification, importing and dropped files.
pub(crate) mod glue;
pub(crate) mod identity;
pub(crate) mod logs;
pub(crate) mod ltpack;
pub(crate) mod new;
pub(crate) mod notes;
pub(crate) mod overview;
/// The user's own project fields: their list, its Preferences page and the editor of a value.
pub(crate) mod own_fields;
pub(crate) mod props;
pub(crate) mod read_check;
pub(crate) mod sample;
/// After a project is made, and on request: the maps of the closest projects of the library.
pub(crate) mod similar;
pub(crate) mod versions;
pub(crate) mod winols;
/// Opening a ZIP: a zipped project, or files to import.
pub(crate) mod zip_open;
