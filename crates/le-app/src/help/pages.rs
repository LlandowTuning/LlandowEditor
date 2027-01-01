//! The help pages. They are files in the crate's `help` folder, built into
//! the program, so Help needs no connection and always matches the build.

use std::sync::LazyLock;

use super::markup::{self, Block};

/// A page, in the order of the contents list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PageId {
    GettingStarted,
    Projects,
    Import,
    HexView,
    Maps,
    MapWindow,
    Compare,
    Search,
    Checksums,
    Exports,
    Backup,
    Extensions,
    Updates,
    Troubleshooting,
}

pub(crate) struct Page {
    pub(crate) id: PageId,
    /// The file's name, which is also how another page links to it.
    pub(crate) file: &'static str,
    pub(crate) text: &'static str,
}

macro_rules! page {
    ($id:ident, $file:literal) => {
        Page { id: PageId::$id, file: $file, text: include_str!(concat!("../../help/", $file)) }
    };
}

/// Every page, in the order of [`PageId`].
pub(crate) const PAGES: &[Page] = &[
    page!(GettingStarted, "getting-started.md"),
    page!(Projects, "projects.md"),
    page!(Import, "import.md"),
    page!(HexView, "hex-view.md"),
    page!(Maps, "maps.md"),
    page!(MapWindow, "map-window.md"),
    page!(Compare, "compare.md"),
    page!(Search, "search.md"),
    page!(Checksums, "checksums.md"),
    page!(Exports, "exports.md"),
    page!(Backup, "backup.md"),
    page!(Extensions, "extensions.md"),
    page!(Updates, "updates.md"),
    page!(Troubleshooting, "troubleshooting.md"),
];

/// A page as the viewer draws it.
pub(crate) struct Parsed {
    pub(crate) title: String,
    pub(crate) blocks: Vec<Block>,
}

/// The pages are read once, the first time Help is used.
static PARSED: LazyLock<Vec<Parsed>> = LazyLock::new(|| {
    PAGES
        .iter()
        .map(|page| {
            let blocks = markup::parse(page.text);
            let title = blocks.iter().find_map(|b| match b {
                Block::Heading { level: 1, text } => Some(markup::words_of(text)),
                _ => None,
            });
            Parsed { title: title.unwrap_or_else(|| page.file.to_owned()), blocks }
        })
        .collect()
});

impl PageId {
    pub(crate) fn parsed(self) -> &'static Parsed {
        &PARSED[self as usize]
    }

    pub(crate) fn title(self) -> &'static str {
        &self.parsed().title
    }

    /// The page a link's target names: `checksums.md`.
    pub(crate) fn from_file(file: &str) -> Option<PageId> {
        PAGES.iter().find(|p| p.file == file).map(|p| p.id)
    }
}
