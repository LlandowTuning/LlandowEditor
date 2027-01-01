//! What became of each file of a run: the rows of the window's table, of the
//! copied text and of the saved CSV file.
use super::{BROKEN, OlsImport};
use le_core::csv_text::quoted;
use std::path::Path;

pub(super) const COLUMNS: [&str; 4] = ["File", "Result", "Project or reason", "Left out"];

pub(super) struct Row {
    pub file: String,
    pub result: &'static str,
    /// The project that was made, or why there is none.
    pub detail: String,
    pub left_out: String,
}

/// How many files ended which way.
#[derive(Default)]
pub(super) struct Counts {
    pub imported: usize,
    pub failed: usize,
    pub skipped: usize,
    /// To be sent, and without a result.
    pub open: usize,
}

impl OlsImport {
    pub(super) fn counts(&self) -> Counts {
        let mut n = Counts::default();
        for file in &self.files {
            match &file.result {
                _ if file.skipped.is_some() => n.skipped += 1,
                Some(Ok(_)) => n.imported += 1,
                Some(Err(_)) => n.failed += 1,
                None => n.open += 1,
            }
        }
        n
    }

    /// Where file `i` stands in the result table: failures first, then what
    /// was not reached, what was imported with something left out, what was
    /// skipped, and last what simply went well.
    pub(super) fn rank(&self, i: usize) -> u8 {
        let file = &self.files[i];
        match &file.result {
            _ if file.skipped.is_some() => 3,
            Some(Err(_)) => 0,
            None => 1,
            Some(Ok(done)) if !done.left_out.is_empty() => 2,
            Some(Ok(_)) => 4,
        }
    }

    /// Why the run ended before every file had its turn.
    pub(super) fn why_ended(&self) -> Option<&'static str> {
        if self.broken { Some(BROKEN) } else { self.stop_reason }
    }

    /// File `i` of the run. `short` names a project from the folder the run filled.
    pub(super) fn row(&self, i: usize, short: bool) -> Row {
        let file = &self.files[i];
        let none = String::new;
        let (result, detail, left_out) = match &file.result {
            _ if file.skipped.is_some() => ("Skipped", file.skipped.clone().unwrap_or_default(), none()),
            Some(Ok(done)) => {
                let from = self.jobs.get(i).map(|job| self.run.as_deref().and_then(Path::parent).unwrap_or(&job.base));
                let folder = from.filter(|_| short).and_then(|from| done.folder.strip_prefix(from).ok()).unwrap_or(&done.folder);
                ("Imported", folder.display().to_string(), done.left_out.join("; "))
            }
            Some(Err(why)) => ("Failed", why.clone(), none()),
            None if file.left.is_some() || self.round.is_none() => ("Not imported", file.left.unwrap_or_default().to_owned(), none()),
            None if file.step > 0 => ("Running", file.stage.clone(), none()),
            None => ("Waiting", none(), none()),
        };
        Row { file: file.name.clone(), result, detail, left_out }
    }

    /// Every file of the run once, the skipped ones last, as the program's
    /// other CSV files are written: quoted cells, CRLF lines and a byte order mark.
    pub(super) fn csv(&self) -> String {
        let mut out = String::from('\u{feff}');
        let mut line = |cells: [&str; 4]| {
            out.push_str(&cells.map(quoted).join(","));
            out.push_str("\r\n");
        };
        line(COLUMNS);
        for i in 0..self.files.len() {
            let row = self.row(i, false);
            line([row.file.as_str(), row.result, row.detail.as_str(), row.left_out.as_str()]);
        }
        out
    }

    /// The counts, then the same rows with tabs between the cells, for pasting
    /// into a message or a spreadsheet.
    pub(super) fn text(&self) -> String {
        let one_line = |cell: &str| cell.replace(['\t', '\r', '\n'], " ");
        let mut out = format!("WinOLS import: {}\n{}\n", self.summary(), COLUMNS.join("\t"));
        for i in 0..self.files.len() {
            let row = self.row(i, false);
            out.push_str(&[row.file.as_str(), row.result, row.detail.as_str(), row.left_out.as_str()].map(one_line).join("\t"));
            out.push('\n');
        }
        out
    }

    /// The counts in words, leaving out what did not happen.
    pub(super) fn summary(&self) -> String {
        let n = self.counts();
        let mut parts = vec![format!("{} imported", n.imported)];
        for (count, what) in [(n.skipped, "skipped"), (n.failed, "failed"), (n.open, "not imported")] {
            if count > 0 {
                parts.push(format!("{count} {what}"));
            }
        }
        parts.join(", ")
    }
}
