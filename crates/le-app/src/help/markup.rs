//! The small part of Markdown the help pages are written in, read into
//! blocks for the viewer and the search.
//!
//! Blocks: `#`, `##` and `###` headings, paragraphs, `- ` bullets, `1. `
//! numbered items, tables of `|` rows with a `|---|` line under the heading
//! row, and fenced code. Inside a line: `**bold**`, `` `code` ``,
//! `[text](page.md)`, `{key:action-id}` for the key a command has now, and
//! `{fixed:label}` for a key that cannot be changed. Nothing nests.
//!
//! Anything else is not an error: it is shown as the text it is, so a page
//! can never lose words to a typing mistake.

/// A piece of a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Inline {
    Text(String),
    Bold(String),
    Code(String),
    /// A link to another page (`checksums.md`) or to a web address.
    Link {
        text: String,
        target: String,
    },
    /// The key of a rebindable command, by its id in the key table.
    Key(String),
    /// A key that cannot be changed, by its label in the shortcut list.
    Fixed(String),
}

pub(crate) type Line = Vec<Inline>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Block {
    Heading { level: u8, text: Line },
    Paragraph(Line),
    Bullets(Vec<Line>),
    Numbered(Vec<Line>),
    Table { head: Vec<Line>, rows: Vec<Vec<Line>> },
    Code(String),
}

pub(crate) fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut paragraph = String::new();
    let flush = |paragraph: &mut String, blocks: &mut Vec<Block>| {
        if !paragraph.is_empty() {
            blocks.push(Block::Paragraph(inlines(paragraph)));
            paragraph.clear();
        }
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        at += 1;
        if line.trim_start().starts_with("```") {
            flush(&mut paragraph, &mut blocks);
            // A fence that is never closed takes the rest of the page as code.
            let end = lines[at..].iter().position(|l| l.trim_start().starts_with("```")).map_or(lines.len(), |n| at + n);
            blocks.push(Block::Code(lines[at..end].join("\n")));
            at = (end + 1).min(lines.len());
        } else if let Some((level, rest)) = heading(line) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Block::Heading { level, text: inlines(rest) });
        } else if line.starts_with('|') && lines.get(at).is_some_and(|l| is_rule(l)) {
            flush(&mut paragraph, &mut blocks);
            let mut rows = Vec::new();
            at += 1;
            while let Some(row) = lines.get(at).filter(|l| l.starts_with('|')) {
                rows.push(cells(row));
                at += 1;
            }
            blocks.push(Block::Table { head: cells(line), rows });
        } else if let Some(first) = item(line) {
            flush(&mut paragraph, &mut blocks);
            let numbered = first.1;
            let mut items = vec![first.0.to_owned()];
            while let Some(next) = lines.get(at) {
                if let Some((text, _)) = item(next).filter(|(_, n)| *n == numbered) {
                    items.push(text.to_owned());
                } else if let Some(last) = items.last_mut().filter(|_| next.starts_with("  ") && !next.trim().is_empty()) {
                    // An indented line carries on the item above it.
                    last.push(' ');
                    last.push_str(next.trim());
                } else {
                    break;
                }
                at += 1;
            }
            let items = items.iter().map(|i| inlines(i)).collect();
            blocks.push(if numbered { Block::Numbered(items) } else { Block::Bullets(items) });
        } else if line.trim().is_empty() {
            flush(&mut paragraph, &mut blocks);
        } else {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(line.trim());
        }
    }
    flush(&mut paragraph, &mut blocks);
    blocks
}

fn heading(line: &str) -> Option<(u8, &str)> {
    [("# ", 1), ("## ", 2), ("### ", 3)].into_iter().find_map(|(mark, level)| Some((level, line.strip_prefix(mark)?.trim())))
}

/// A list item's text, and whether it is numbered.
fn item(line: &str) -> Option<(&str, bool)> {
    if let Some(rest) = line.strip_prefix("- ") {
        return Some((rest.trim(), false));
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = line.get(digits..)?.strip_prefix(". ")?;
    (digits > 0).then_some((rest.trim(), true))
}

/// The line under a table's heading row: `|---|---|`.
fn is_rule(line: &str) -> bool {
    line.starts_with('|') && line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

fn cells(row: &str) -> Vec<Line> {
    let row = row.trim().trim_start_matches('|');
    let row = row.strip_suffix('|').unwrap_or(row);
    row.split('|').map(|cell| inlines(cell.trim())).collect()
}

pub(crate) fn inlines(text: &str) -> Line {
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some((piece, after)) = marked(rest) {
            if !plain.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut plain)));
            }
            out.push(piece);
            rest = after;
        } else {
            plain.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    if !plain.is_empty() {
        out.push(Inline::Text(plain));
    }
    out
}

/// The marked piece `text` starts with, and what follows it. A mark that is
/// never closed, or that holds nothing, is not a mark.
fn marked(text: &str) -> Option<(Inline, &str)> {
    let between = |open: &str, close: &str| {
        let inner = text.strip_prefix(open)?;
        let end = inner.find(close)?;
        (end > 0).then(|| (&inner[..end], &inner[end + close.len()..]))
    };
    if let Some((inner, after)) = between("**", "**") {
        return Some((Inline::Bold(inner.to_owned()), after));
    }
    if let Some((inner, after)) = between("`", "`") {
        return Some((Inline::Code(inner.to_owned()), after));
    }
    if let Some((inner, after)) = between("{key:", "}") {
        return Some((Inline::Key(inner.trim().to_owned()), after));
    }
    if let Some((inner, after)) = between("{fixed:", "}") {
        return Some((Inline::Fixed(inner.trim().to_owned()), after));
    }
    let (label, after) = between("[", "](")?;
    let end = after.find(')')?;
    let target = &after[..end];
    (!target.is_empty() && !target.contains(char::is_whitespace) && !label.contains('['))
        .then(|| (Inline::Link { text: label.to_owned(), target: target.to_owned() }, &after[end + 1..]))
}

/// A line as plain words, for the search. Keys are left out: they change.
pub(crate) fn words_of(line: &[Inline]) -> String {
    let mut out = String::new();
    for piece in line {
        match piece {
            Inline::Text(t) | Inline::Bold(t) | Inline::Code(t) | Inline::Link { text: t, .. } => out.push_str(t),
            Inline::Key(_) | Inline::Fixed(_) => out.push(' '),
        }
    }
    out
}
