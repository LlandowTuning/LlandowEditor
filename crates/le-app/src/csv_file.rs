//! Asking where to save a CSV file, and saving it.
use std::path::Path;

/// Ask where, then save `text`. A cancelled dialog is not an error.
pub(crate) fn save_as(title: &str, file_name: String, text: &str) -> Result<(), String> {
    let Some(path) = rfd::FileDialog::new().set_title(title).add_filter("CSV", &["csv"]).set_file_name(file_name).save_file() else {
        return Ok(());
    };
    write(&path, text)
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    le_core::project::fsio::atomic_write(path, text.as_bytes()).map_err(|e| format!("Not exported: {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_is_saved_as_given_and_a_file_that_cannot_be_written_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("list.csv");
        write(&path, "\u{feff}1\r\n").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), "\u{feff}1\r\n".as_bytes());

        // A folder stands where the file should go.
        let taken = dir.path().join("taken.csv");
        std::fs::create_dir(&taken).unwrap();
        let why = write(&taken, "1").unwrap_err();
        assert!(why.starts_with("Not exported: ") && why.contains("taken.csv"), "{why}");
        assert!(taken.is_dir());
    }
}
