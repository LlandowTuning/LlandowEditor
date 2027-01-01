//! The sorting rules on made-up names and bytes.

use super::*;

/// Made-up files: a name, a date and the bytes.
struct Made(Vec<(Candidate, Vec<u8>)>);

impl Made {
    fn new(files: &[(&str, i64, Vec<u8>)]) -> Self {
        Self(
            files
                .iter()
                .map(|(name, date, bytes)| {
                    (Candidate { name: (*name).into(), size: bytes.len() as u64, modified: Some(*date) }, bytes.clone())
                })
                .collect(),
        )
    }

    fn files(&self) -> Vec<Candidate> {
        self.0.iter().map(|(file, _)| file.clone()).collect()
    }

    fn propose(&mut self, subfolders: bool) -> Proposal {
        propose(&self.files(), subfolders, self)
    }

    /// The proposed projects as lists of names, the Original first with a star.
    fn names(&self, proposal: &Proposal) -> Vec<Vec<String>> {
        let name = |file: usize| self.0[file].0.name.clone();
        proposal
            .groups
            .iter()
            .map(|group| {
                let original = group.original.map(|file| format!("*{}", name(file)));
                original.into_iter().chain(group.versions().map(name)).collect()
            })
            .collect()
    }
}

impl Content for Made {
    fn estimate(&mut self, a: usize, b: usize) -> f64 {
        sketch_share(&sketch(&self.0[a].1), &sketch(&self.0[b].1))
    }

    fn share(&mut self, a: usize, b: usize) -> Option<f64> {
        let (x, y) = (&self.0[a].1, &self.0[b].1);
        Some(crate::compare::agreement(x, y, 0..x.len(), 0))
    }
}

/// An image of `len` bytes that depends on `seed`, with `changed` bytes altered.
fn image(seed: u8, len: usize, changed: usize) -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed).rotate_left((i / 251) as u32 % 8)).collect();
    for byte in bytes.iter_mut().skip(len / 3).take(changed) {
        *byte = !*byte;
    }
    bytes
}

#[test]
fn files_are_sorted_by_folder_then_name_then_content() {
    let mut made = Made::new(&[
        // A job folder: one project, whatever the names say. The longer file cannot be a version.
        ("AB12CDE/read.bin", 10, image(1, 8000, 0)),
        ("AB12CDE/stage1.bin", 20, image(1, 8000, 40)),
        ("AB12CDE/eeprom.bin", 10, image(9, 512, 0)),
        // Loose files: by name, the same base with a suffix or another ending.
        ("golf.ori", 30, image(2, 8000, 0)),
        ("golf_stage1.bin", 40, image(2, 8000, 3000)),
        ("golf dpf off.mod", 50, image(2, 8000, 3500)),
        // The same name with another length is not a version.
        ("golf_big.bin", 50, image(2, 9000, 0)),
        // No name in common: by content, here with a file of the job folder.
        ("copy of tune.bin", 60, image(1, 8000, 45)),
        // Like nothing else.
        ("passat.bin", 70, image(3, 8000, 0)),
        // Another car's read of the same length in the job folder.
        ("AB12CDE/zafira.bin", 15, image(7, 8000, 0)),
    ]);
    let proposal = made.propose(true);
    assert_eq!(
        made.names(&proposal),
        [
            vec!["*AB12CDE/eeprom.bin"],
            vec!["*AB12CDE/read.bin", "AB12CDE/stage1.bin", "copy of tune.bin"],
            vec!["*AB12CDE/zafira.bin"],
            vec!["*golf.ori", "golf dpf off.mod", "golf_stage1.bin"],
            vec!["*golf_big.bin"],
            vec!["*passat.bin"],
        ]
    );
    let files = made.files();
    let why = |name: &str| proposal.why[files.iter().position(|file| file.name == name).unwrap()].text(&files);
    assert_eq!(why("AB12CDE/stage1.bin"), "same folder and length");
    assert_eq!(why("golf dpf off.mod"), "same name “golf” and length");
    assert_eq!(why("copy of tune.bin"), "99.9% of its bytes equal AB12CDE/stage1.bin");
    assert_eq!(why("passat.bin"), "no other file fits it");
    assert_eq!(why("AB12CDE/zafira.bin"), "same folder and length as read.bin, but little in common with it");

    // Without rule 1 the job folder is sorted like loose files: its two reads
    // have nothing but hint words for names, so content joins them.
    let loose = made.propose(false);
    assert_eq!(made.names(&loose)[1], ["*AB12CDE/read.bin", "AB12CDE/stage1.bin", "copy of tune.bin"]);
    assert!(matches!(loose.why[1], Why::SameContent { with: 7, .. }), "{:?}", loose.why[1]);
}

#[test]
fn the_original_is_the_named_file_else_the_oldest_and_a_tie_is_left_open() {
    let file = |name: &str, date: Option<i64>| Candidate { name: name.into(), size: 4, modified: date };
    let pick = |files: &[Candidate]| choose_original(files, &(0..files.len()).collect::<Vec<_>>());

    // A name hint beats the date, as a word or as an ending.
    assert_eq!(pick(&[file("a.bin", Some(1)), file("a_ori.bin", Some(9))]), (Some(1), Chosen::Named));
    assert_eq!(pick(&[file("a.bin", Some(1)), file("b.ORI", Some(9))]), (Some(1), Chosen::Named));
    // So does being the only file not named as modified.
    assert_eq!(pick(&[file("a stage2.bin", Some(1)), file("a.bin", Some(9)), file("a.mod", Some(2))]), (Some(1), Chosen::NotModified));
    // Without a hint, the oldest.
    assert_eq!(pick(&[file("a.bin", Some(5)), file("b.bin", Some(3)), file("c.bin", Some(4))]), (Some(1), Chosen::Oldest));
    assert_eq!(pick(&[file("a_mod.bin", Some(5)), file("b.bin", Some(4)), file("c.bin", Some(3))]), (Some(2), Chosen::OldestLikely));
    // A tie, or a file without a date, is for the user.
    assert_eq!(pick(&[file("a.bin", Some(3)), file("b.bin", Some(3)), file("c.bin", Some(4))]), (None, Chosen::Unclear));
    assert_eq!(pick(&[file("a.bin", Some(3)), file("b.bin", None)]), (None, Chosen::Unclear));
    assert_eq!(pick(&[file("a_ori.bin", Some(3)), file("b_stock.bin", Some(3))]), (None, Chosen::Unclear));
    assert_eq!(pick(&[file("a.bin", None)]), (Some(0), Chosen::Only));

    // A name that says both is a modified file.
    assert_eq!(name_hint("golf_ori_dpf_off.bin"), Some(NameHint::Modified));
    assert_eq!(name_hint("standard.bin"), Some(NameHint::Original));
    assert_eq!(name_hint("st2.bin"), Some(NameHint::Modified));
    assert_eq!(name_hint("st.bin"), None);
    assert_eq!(name_hint("original_software_0281012345.bin"), Some(NameHint::Original));
    assert_eq!(base_name("Golf TDI Stage 1 (2).bin"), ["golf", "tdi", "2"]);
    assert!(base_name("ori.bin").is_empty());
}

#[test]
fn a_tie_blocks_only_its_own_project_and_the_user_can_change_the_proposal() {
    let mut made = Made::new(&[
        ("a/one.bin", 5, image(1, 600, 0)),
        ("a/two.bin", 5, image(1, 600, 9)),
        ("b/ori.bin", 1, image(2, 600, 0)),
        ("b/tune.bin", 2, image(2, 600, 9)),
        ("b/small.bin", 3, image(2, 300, 0)),
    ]);
    let files = made.files();
    let mut proposal = made.propose(true);
    assert_eq!(made.names(&proposal), [vec!["a/one.bin", "a/two.bin"], vec!["*b/ori.bin", "b/tune.bin"], vec!["*b/small.bin"]]);
    assert_eq!(proposal.groups[0].chosen, Chosen::Unclear);

    proposal.make_original(1);
    assert_eq!(made.names(&proposal)[0], ["*a/two.bin", "a/one.bin"]);

    // A version must be as long as its Original.
    let refused = proposal.move_beside(&files, 4, 2).unwrap_err();
    assert_eq!(refused, "A version must be as long as its Original: b/small.bin has 300 bytes and b/ori.bin has 600.");

    // Moving the Original away leaves the rest to rule 4 again.
    proposal.move_beside(&files, 2, 0).unwrap();
    assert_eq!(made.names(&proposal), [vec!["*a/two.bin", "a/one.bin", "b/ori.bin"], vec!["*b/tune.bin"], vec!["*b/small.bin"]]);
    assert_eq!(proposal.why[2], Why::ByUser);

    proposal.own_project(&files, 0);
    proposal.leave_out(&files, 3);
    assert_eq!(made.names(&proposal), [vec!["*a/two.bin", "b/ori.bin"], vec!["*a/one.bin"], vec!["*b/small.bin"]]);
    assert_eq!(proposal.left_out, [3]);
    proposal.own_project(&files, 3);
    assert!(proposal.left_out.is_empty());
    assert_eq!(made.names(&proposal).last().unwrap(), &["*b/tune.bin"]);

    // Every file is in one place only.
    let mut all: Vec<usize> = proposal.groups.iter().flat_map(|group| group.members.clone()).collect();
    all.sort();
    assert_eq!(all, [0, 1, 2, 3, 4]);
}
