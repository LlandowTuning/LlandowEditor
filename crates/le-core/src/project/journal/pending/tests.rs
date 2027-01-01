use super::*;
use crate::edit::Patch;
use crate::project::{JOURNAL, Project, journal};

struct Sample {
    root: PathBuf,
    file: PathBuf,
    start: usize,
    full: Vec<u8>,
}

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn patches() -> [Patch; 2] {
    [Patch { offset: 0, before: vec![0], after: vec![7] }, Patch { offset: 7, before: vec![0], after: vec![8] }]
}

impl Sample {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("lt-journal-batch-{}.ltproj", uuid::Uuid::new_v4()));
        let file = root.join(JOURNAL);
        let mut project = Project::create(&root, "Test", vec![0; 8]).unwrap();
        project.write(0, 2, &[9]).unwrap();
        project.flush().unwrap();
        let start = fs::metadata(&file).unwrap().len() as usize;
        assert_eq!(project.write_batch(0, &patches()).unwrap(), 3);
        project.flush().unwrap();
        assert_eq!(project.acknowledged(), 3);
        drop(project);
        assert!(!path(&file).exists());
        let full = fs::read(&file).unwrap();
        assert_eq!(full.split_inclusive(|&b| b == b'\n').count(), 4, "ordinary v1 header plus three records");
        Self { root, file, start, full }
    }

    /// Recreate the exact disk image after any number of bytes from the
    /// staged write have reached the journal, including after the last sync.
    fn interrupt(&self, end: usize) {
        fs::write(&self.file, &self.full[..self.start]).unwrap();
        let mut lines = self.full[self.start..].to_vec();
        Marker::stage(&self.file, self.start as u64, &mut lines, &Sha256::new_with_prefix(&self.full)).unwrap();
        fs::write(&self.file, &self.full[..end]).unwrap();
    }

    fn unchanged_on_refusal(&self) {
        let marker = fs::read(path(&self.file)).unwrap();
        let before = fs::read(&self.file).ok();
        assert!(Project::open_read_only(&self.root).is_err());
        assert!(Project::open(&self.root).is_err());
        assert_eq!(fs::read(&self.file).ok(), before);
        assert_eq!(fs::read(path(&self.file)).unwrap(), marker);
    }
}

#[test]
fn interruption_before_between_during_and_after_lines_recovers_once() {
    let sample = Sample::new();
    let first_end = sample.start + sample.full[sample.start..].iter().position(|&b| b == b'\n').unwrap() + 1;
    for end in [sample.start, sample.start + 13, first_end, first_end + 13, sample.full.len() - 1, sample.full.len()] {
        sample.interrupt(end);
        let marker = fs::read(path(&sample.file)).unwrap();
        let reader = Project::open_read_only(&sample.root).unwrap();
        assert_eq!(reader.working(0).unwrap(), &[7, 0, 9, 0, 0, 0, 0, 8]);
        assert!(reader.report().journal_note.is_some());
        assert_eq!(fs::read(&sample.file).unwrap(), sample.full[..end]);
        assert_eq!(fs::read(path(&sample.file)).unwrap(), marker);
        drop(reader);

        let mut writer = Project::open(&sample.root).unwrap();
        assert_eq!(writer.working(0).unwrap(), &[7, 0, 9, 0, 0, 0, 0, 8]);
        assert_eq!(writer.report().recovered_edits, 3);
        assert_eq!(fs::read(&sample.file).unwrap(), sample.full);
        assert!(!path(&sample.file).exists());
        assert_eq!(writer.write(0, 3, &[6]).unwrap(), 4);
        writer.flush().unwrap();
        drop(writer);
        let next = Project::open(&sample.root).unwrap();
        assert_eq!(next.working(0).unwrap(), &[7, 0, 9, 6, 0, 0, 0, 8]);
        assert!(next.report().journal_note.is_none());
    }
}

#[test]
fn conflicting_prefix_tail_missing_journal_and_damaged_marker_are_preserved() {
    let sample = Sample::new();
    sample.interrupt(sample.start + 7);
    for index in [12, sample.start + 3] {
        let mut changed = sample.full[..sample.start + 7].to_vec();
        changed[index] ^= 1;
        fs::write(&sample.file, &changed).unwrap();
        sample.unchanged_on_refusal();
    }
    fs::write(&sample.file, []).unwrap();
    sample.unchanged_on_refusal();
    fs::remove_file(&sample.file).unwrap();
    sample.unchanged_on_refusal();
    fs::write(&sample.file, &sample.full[..sample.start]).unwrap();
    fs::write(path(&sample.file), b"interrupted").unwrap();
    sample.unchanged_on_refusal();
}

#[test]
fn a_valid_marker_is_never_written_back_before_checking_the_working_base() {
    let mut sample = Sample::new();
    let mut records = journal::read(&sample.file).unwrap().records;
    records.last_mut().unwrap().before = "05".to_owned();
    sample.full.truncate(sample.start);
    for r in &records[1..] {
        sample.full.extend_from_slice(journal::line(&serde_json::to_string(r).unwrap()).as_bytes());
    }
    sample.interrupt(sample.start + 9);
    assert_eq!(journal::read(&sample.file).unwrap().records.len(), 3);
    sample.unchanged_on_refusal();
}

#[test]
fn recheck_even_same_length_changes_between_inspection_and_recovery() {
    let sample = Sample::new();
    sample.interrupt(sample.start + 9);
    for target in [&sample.file, &path(&sample.file)] {
        let (contents, state) = journal::read_for_replay(&sample.file).unwrap();
        let before = fs::read(target).unwrap();
        let mut changed = before.clone();
        changed[0] ^= 1;
        fs::write(target, &changed).unwrap();
        assert!(journal::Journal::resume(&sample.file, contents.good_len, 4, state).is_err());
        assert_eq!(fs::read(target).unwrap(), changed);
        assert!(path(&sample.file).exists());
        fs::write(target, before).unwrap();
    }
}

#[test]
fn staging_failure_stops_writer_without_acknowledging_or_appending_the_group() {
    let sample = Sample::new();
    fs::write(&sample.file, &sample.full[..sample.start]).unwrap();
    let mut writer = Project::open(&sample.root).unwrap();
    fs::write(path(&sample.file), b"unrelated").unwrap();
    writer.write_batch(0, &patches()).unwrap();
    assert!(writer.flush().is_err());
    assert_eq!(writer.acknowledged(), 1);
    assert_eq!(fs::read(&sample.file).unwrap(), sample.full[..sample.start]);
    assert_eq!(fs::read(path(&sample.file)).unwrap(), b"unrelated");
}

#[test]
fn failed_append_after_staging_retains_the_actual_writer_intent() {
    let sample = Sample::new();
    let contents = journal::read(&sample.file).unwrap();
    let element = &contents.records[0].element_id;
    let mut writer = journal::Journal::open(&sample.file, contents.good_len, 4).unwrap();
    writer.append(element, 1, &[0], &[4]).unwrap();
    let append = |seq, offset| journal::Record { seq, offset, element_id: element.clone(), before: "00".into(), after: "05".into() };
    // A read-only handle injects a real write failure after publishing the
    // marker, without a special test path through the production writer.
    writer.file = File::open(&sample.file).unwrap();
    writer.file.seek(io::SeekFrom::End(0)).unwrap();
    assert!(writer.append_batch(&[append(5, 3), append(6, 6)]).is_err());
    assert_eq!(writer.next_seq(), 5);
    assert!(path(&sample.file).exists());
    writer.file = fs::OpenOptions::new().read(true).write(true).open(&sample.file).unwrap();
    writer.file.seek(io::SeekFrom::End(0)).unwrap();
    assert!(writer.append(element, 3, &[0], &[6]).is_err(), "a direct caller must also reopen before retrying");
    drop(writer);
    let writer = Project::open(&sample.root).unwrap();
    assert_eq!(writer.working(0).unwrap(), &[7, 4, 9, 5, 0, 0, 5, 8]);
    assert_eq!(writer.report().recovered_edits, 6);
    assert!(!path(&sample.file).exists());
}
