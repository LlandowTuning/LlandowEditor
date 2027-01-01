//! Search over the help pages: whole words, upper or lower case alike, a
//! page whose title holds the words first. The index is made once.

use std::sync::LazyLock;

use super::markup::{self, Block};
use super::pages::{PAGES, PageId};

/// Lines shown under one page in the results.
const LINES_A_PAGE: usize = 4;
/// How much of a long line is shown round the word that was found, in bytes.
const BEFORE: usize = 60;
const SHOWN: usize = 180;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Title,
    Heading,
    Body,
}

/// One searchable line of a page: a heading, a paragraph, a list item or a table row.
struct Entry {
    page: PageId,
    /// The block of the page it is in, to scroll there.
    block: usize,
    kind: Kind,
    text: String,
    words: Vec<String>,
}

/// A line that holds a word of the search.
pub(crate) struct Hit {
    pub(crate) block: usize,
    /// The line round the first word found, in pieces; `true` marks a found word.
    pub(crate) snippet: Vec<(String, bool)>,
}

pub(crate) struct PageHits {
    pub(crate) page: PageId,
    pub(crate) lines: Vec<Hit>,
    score: usize,
}

static INDEX: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    let mut index = Vec::new();
    for page in PAGES {
        for (block, content) in page.id.parsed().blocks.iter().enumerate() {
            let mut add = |kind, text: String| {
                let words = words(&text);
                index.push(Entry { page: page.id, block, kind, text, words });
            };
            match content {
                Block::Heading { level, text } => add(if *level == 1 { Kind::Title } else { Kind::Heading }, markup::words_of(text)),
                Block::Paragraph(line) => add(Kind::Body, markup::words_of(line)),
                Block::Bullets(items) | Block::Numbered(items) => items.iter().for_each(|item| add(Kind::Body, markup::words_of(item))),
                Block::Table { rows, .. } => {
                    for row in rows {
                        add(Kind::Body, row.iter().map(|cell| markup::words_of(cell)).collect::<Vec<_>>().join(": "));
                    }
                }
                Block::Code(text) => add(Kind::Body, text.clone()),
            }
        }
    }
    index
});

/// Where the words of a text start and end.
fn spans(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (at, c) in text.char_indices() {
        if c.is_alphanumeric() {
            start.get_or_insert(at);
        } else if let Some(from) = start.take() {
            out.push((from, at));
        }
    }
    out.extend(start.map(|from| (from, text.len())));
    out
}

/// A word as it is compared: in lower case and without a plural's ending,
/// so that "checksum" finds "checksums" and the other way round.
fn normal(word: &str) -> String {
    let word = word.to_lowercase();
    if let Some(stem) = word.strip_suffix("sses") {
        format!("{stem}ss")
    } else if let Some(stem) = word.strip_suffix("xes") {
        format!("{stem}x")
    } else if word.chars().count() <= 3 || word.ends_with("ss") {
        word
    } else {
        word.strip_suffix('s').map(str::to_owned).unwrap_or(word)
    }
}

fn words(text: &str) -> Vec<String> {
    spans(text).into_iter().map(|(from, to)| normal(&text[from..to])).collect()
}

/// The pages that hold every word of `query`, best first, each with the
/// lines that hold one of the words.
pub(crate) fn search(query: &str) -> Vec<PageHits> {
    let wanted = words(query);
    if wanted.is_empty() {
        return Vec::new();
    }
    let holds = |entry: &Entry| wanted.iter().filter(|w| entry.words.contains(w)).count();
    let mut found = Vec::new();
    for page in PAGES {
        let id = page.id;
        let entries = || INDEX.iter().filter(move |e| e.page == id);
        if !wanted.iter().all(|w| entries().any(|e| e.words.contains(w))) {
            continue;
        }
        let score = entries()
            .map(|e| match (e.kind, holds(e)) {
                (_, 0) => 0,
                (Kind::Title, n) => 1000 * n,
                (Kind::Heading, _) => 10,
                (Kind::Body, _) => 1,
            })
            .sum();
        // The lines that hold most of the words, shown as they come on the page.
        let mut lines: Vec<&Entry> = entries().filter(|e| e.kind != Kind::Title && holds(e) > 0).collect();
        lines.sort_by_key(|e| std::cmp::Reverse(holds(e)));
        lines.truncate(LINES_A_PAGE);
        lines.sort_by_key(|e| e.block);
        let lines = lines.into_iter().map(|e| Hit { block: e.block, snippet: snippet(&e.text, &wanted) }).collect();
        found.push(PageHits { page: id, lines, score });
    }
    found.sort_by_key(|p| std::cmp::Reverse(p.score));
    found
}

/// The part of `text` round the first wanted word, cut at whole words.
fn snippet(text: &str, wanted: &[String]) -> Vec<(String, bool)> {
    let spans: Vec<(usize, usize, bool)> =
        spans(text).into_iter().map(|(from, to)| (from, to, wanted.contains(&normal(&text[from..to])))).collect();
    let first = spans.iter().find(|s| s.2).map_or((0, 0), |s| (s.0, s.1));
    let from = if first.0 <= BEFORE { 0 } else { spans.iter().map(|s| s.0).find(|start| first.0 - start <= BEFORE).unwrap_or(first.0) };
    let to = if text.len() - from <= SHOWN {
        text.len()
    } else {
        spans.iter().map(|s| s.1).take_while(|end| *end <= from + SHOWN).last().unwrap_or(first.1).max(first.1)
    };
    let mut pieces = Vec::new();
    let mut at = from;
    let mut plain = String::from(if from > 0 { "… " } else { "" });
    for (start, end, found) in spans.into_iter().filter(|s| s.0 >= from && s.1 <= to) {
        plain.push_str(&text[at..start]);
        if found {
            pieces.push((std::mem::take(&mut plain), false));
            pieces.push((text[start..end].to_owned(), true));
        } else {
            plain.push_str(&text[start..end]);
        }
        at = end;
    }
    plain.push_str(if to < text.len() { " …" } else { &text[at..to] });
    pieces.push((plain, false));
    pieces.retain(|(text, _)| !text.is_empty());
    pieces
}
