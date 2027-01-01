//! `checksums.json`: a project's checksum blocks and original evidence
//! (SPEC3 CHK-1, CHK-2). Optional: a project without the file has no blocks.
//! It carries the project's `schemaVersion` ([`super::schema`]): missing or 0 is
//! invalid, and a file from a newer build is neither read nor written over.

use std::io;
use std::path::Path;

use super::fsio::atomic_write;
use super::schema;
use crate::checksum::ChecksumsFile;

pub const FILE: &str = "checksums.json";

/// Read the project's checksum configuration. A missing file is an empty one;
/// one that cannot be read, or that a newer build wrote, is an error naming it.
pub fn load(root: &Path) -> io::Result<ChecksumsFile> {
    let path = root.join(FILE);
    match super::fsio::read_confined(root, &path, crate::limits::MAX_PROJECT_JSON_BYTES) {
        Ok(bytes) => {
            let invalid = |why: String| io::Error::new(io::ErrorKind::InvalidData, why);
            let raw: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| invalid(format!("{FILE}: {e}")))?;
            schema::check(&path, &raw).map_err(|e| invalid(e.to_string()))?;
            serde_json::from_value(raw).map_err(|e| invalid(format!("{FILE}: {e}")))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(ChecksumsFile::new()),
        Err(e) => Err(e),
    }
}

/// Write it whole and rename it into place. A file a newer build wrote is not
/// replaced: that is an error naming the file and its schema.
pub fn save(root: &Path, file: &ChecksumsFile) -> io::Result<()> {
    schema::refuse_if_newer(&root.join(FILE)).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    let bytes = super::json_bytes(FILE, file)?;
    atomic_write(&root.join(FILE), &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checksum::{Algorithm, Block, Order, Storage};

    #[test]
    fn missing_is_empty_and_saved_reads_back() {
        let dir = std::env::temp_dir().join(format!("lt-checksums-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(load(&dir).unwrap(), ChecksumsFile::new());
        let mut file = ChecksumsFile::new();
        file.blocks.push(Block::new(
            "b",
            Algorithm::MULTIPOINT,
            vec![0..8],
            Storage { offset: 8, order: Order::Little, with_complement: true },
        ));
        save(&dir, &file).unwrap();
        assert_eq!(load(&dir).unwrap(), file);
        std::fs::write(dir.join(FILE), b"not json").unwrap();
        assert!(load(&dir).is_err(), "a damaged file is reported, not treated as empty");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
