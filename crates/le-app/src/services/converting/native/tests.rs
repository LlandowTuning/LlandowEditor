use super::*;
use crate::services::hosted_import;
use le_core::maps::Pack;
use le_core::project::{self, Project, fsio};
use le_core::{
    ltdef,
    maps::{MapDef, Origin},
    project::VersionProps,
    provenance::Conversion,
};
use le_services::project_import::{Format, HistoryEntry, NativeProject, NativeSelection};
use le_services::project_import::{Image, Input, Proposal, Request};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use std::{fs, sync::Arc};

struct Package(PathBuf);
impl NativeProject for Package {
    fn root(&self) -> &Path {
        &self.0
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    root: PathBuf,
    request: Request,
    proposal: Proposal,
}
// A one-bit rounding change during JSON reload would invalidate the whole pack.
const SCALE: f64 = 0.09102222222222223;

impl Fixture {
    fn new() -> Self {
        Self::build(false, false)
    }

    fn build(version_only: bool, history: bool) -> Self {
        Self::sized(version_only, history, false)
    }

    fn sized(version_only: bool, history: bool, large: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("temporary.ltproj");
        let mut source = b"test".to_vec();
        let mut proposal = Proposal { element: "image".into(), ..Default::default() };
        let images: &[u8] = if history { &[3, 7, 7] } else { &[3, 7] };
        for &byte in images {
            let bytes = vec![byte; 256];
            let offset = Some(source.len());
            source.extend_from_slice(&bytes);
            proposal.images.push(Image { index: 0, offset, sha256: fsio::sha256_hex(&bytes), bytes, layout: None, placements: vec![] });
        }
        proposal.metadata.insert("make".into(), "Example".into());
        let mut p = Project::create(&root, "Provider", proposal.images[0].bytes.clone()).unwrap();
        p.set_property("source.make", "Example").unwrap();
        let id = p.versions().original_version_id.clone();
        if history {
            // Slot 1 depends on slot 2. They are intentionally byte-identical.
            for (slot, name, comment, parent) in
                [(0, "Original", "\tSource\r\n notes  ", None), (1, "Nested", " \t", Some(2)), (2, "Modified", "", None)]
            {
                proposal.history.push(HistoryEntry {
                    offset: proposal.images[slot].offset.unwrap(),
                    name: name.into(),
                    comment: comment.into(),
                    parent,
                });
            }
            let child = p.import_version(&id, 0, proposal.images[2].bytes.clone(), VersionProps::named("Modified")).unwrap();
            let nested = p.import_version(&child, 0, proposal.images[1].bytes.clone(), VersionProps::named("Nested")).unwrap();
            p.set_imported_version_details(&child, true, None).unwrap();
            p.add_imported_comment(&id, "WinOLS", &proposal.history[0].comment).unwrap();
            p.add_imported_comment(&nested, "WinOLS", &proposal.history[1].comment).unwrap();
            proposal.project_comment = "  Project\r\n\tcomment  ".into();
            p.add_imported_project_comment("WinOLS", &proposal.project_comment).unwrap();
        } else if !version_only {
            p.import_with_layout(&id, 0, proposal.images[1].bytes.clone(), VersionProps::named("Modified"), None, None).unwrap();
        }
        let provider = hosted_import::converter("fixture");
        let conversion = Conversion { provider: provider.clone(), element: "Original".into(), notes: vec![] };
        if large {
            source.resize((128 << 20) + 1, 0);
        }
        p.keep_converted_bytes(&id, Path::new("selected.ols"), conversion, &source).unwrap();
        let mut pack = Pack::new("Torque", Origin::User);
        if large {
            for offset in 0..256 {
                let mut map = MapDef::new("Limit", &p.active_element().element_id, offset, 1, 1, le_core::DataMode::U8);
                map.comment = "x".repeat(le_core::limits::MAX_TEXT_BYTES);
                pack.maps.push(map);
            }
        } else {
            pack.maps.push(MapDef::new("Limit", &p.active_element().element_id, 12, 2, 1, le_core::DataMode::U8));
        }
        pack.maps[0].factor = SCALE;
        let bytes = ltdef::export(p.manifest(), None, &pack, None).unwrap().into_bytes();
        let mut pack = super::super::read_maps(&bytes, &p.active_element().element_id, p.original(0).unwrap()).unwrap().0.pack;
        hosted_import::stamp_source(&mut pack, Path::new("selected.ols"), provider);
        if !version_only {
            p.save_pack(pack).unwrap();
        }
        p.close();
        proposal.definition = Some(bytes);
        let mut request = Request {
            element: "image".into(),
            inputs: vec![Input { format: Format::Ols, bytes: Arc::new(source) }],
            retain_inputs: true,
            responsibility_accepted: true,
            order: None,
        };
        if version_only {
            request.inputs.push(Input { format: Format::Parent, bytes: Arc::new(vec![0; 256]) });
        }
        Self { dir, root, request, proposal }
    }

    fn get(&self, children: &[usize], include_maps: bool) -> Result<Delivered, String> {
        validate(
            Box::new(Package(self.root.clone())),
            &NativeSelection {
                request: &self.request,
                proposal: &self.proposal,
                original: 0,
                children,
                include_maps,
                name: "selected.ols",
            },
        )
    }

    fn destination(&self) -> PathBuf {
        let folder = self.dir.path().join("installed.ltproj");
        fs::create_dir(&folder).unwrap();
        folder
    }
}

#[test]
#[ignore = "large synthetic project exercises disk and memory budgets"]
fn large_ols_native_project_preserves_source_and_definition_after_reopen() {
    let fixture = Fixture::sized(false, false, true);
    assert!(fixture.proposal.definition.as_ref().unwrap().len() > 16 << 20);
    let project = fixture.get(&[1], true).unwrap();
    let dst = fixture.destination();
    project.install(&dst, "Large", &BTreeMap::new()).unwrap().close();
    let p = Project::open_read_only(&dst).unwrap();
    let source = &p.attachments().unwrap()[0];
    assert_eq!(source.length, (128 << 20) + 1);
    assert_eq!(source.sha256, fsio::sha256_hex(&fixture.request.inputs[0].bytes));
    let pack = p.pack_list().next().unwrap().0;
    assert_eq!(pack.maps.len(), 256);
    assert_eq!(pack.maps[255].comment.len(), le_core::limits::MAX_TEXT_BYTES);
}

#[test]
fn hierarchy_and_verbatim_comments_survive_install_and_reopen() {
    let fixture = Fixture::build(false, true);
    let got = fixture.get(&[1, 2], true).unwrap();
    let dst = fixture.destination();
    got.install(&dst, "Workshop", &BTreeMap::new()).unwrap().close();
    let p = Project::open_read_only(&dst).unwrap();
    let versions = &p.versions().versions;
    assert_eq!(versions.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Original", "Modified", "Nested"]);
    assert_eq!(versions[1].parent_id.as_ref(), Some(&versions[0].version_id));
    assert_eq!(versions[1].display_parent_id(), None);
    assert_eq!(versions[2].display_parent_id(), Some(versions[1].version_id.as_str()));
    assert_eq!(versions[2].parent_id.as_ref(), Some(&versions[1].version_id));
    let comments = p.comments().unwrap();
    assert_eq!(comments.len(), 3);
    assert_eq!(comments[0].version_id.as_ref(), Some(&versions[0].version_id));
    assert_eq!(comments[0].text, "\tSource\r\n notes  ");
    assert_eq!(comments[1].version_id.as_ref(), Some(&versions[2].version_id));
    assert_eq!(comments[1].text, " \t");
    assert_eq!(comments[2].version_id, None);
    assert_eq!(comments[2].text, fixture.proposal.project_comment);
    assert_eq!(comments[2].author, "WinOLS");
    assert_eq!(p.verify_versions().unwrap(), 3);
}

#[test]
fn project_comment_requires_an_exact_match_even_without_version_history() {
    let mut fixture = Fixture::new();
    fixture.proposal.project_comment = "Private note\r\n".into();
    assert!(fixture.get(&[1], true).is_err()); // Missing in the package.
    let mut p = Project::open(&fixture.root).unwrap();
    p.add_imported_project_comment("WinOLS", &fixture.proposal.project_comment).unwrap();
    p.close();
    let reviewed = fixture.get(&[1], true).unwrap();
    fixture.proposal.project_comment.pop();
    assert!(fixture.get(&[1], true).is_err());
    fixture.proposal.project_comment.clear();
    assert!(fixture.get(&[1], true).is_err()); // Missing from the review.
    fixture.proposal.project_comment = "Private note\r\n".into();
    let mut p = Project::open(&fixture.root).unwrap();
    p.add_imported_project_comment("WinOLS", &fixture.proposal.project_comment).unwrap();
    p.close();
    assert!(fixture.get(&[1], true).is_err());
    assert!(reviewed.original().is_err());
}

#[test]
fn project_comment_must_have_its_own_id_and_remain_separate_from_versions() {
    let fixture = Fixture::build(false, true);
    let path = fixture.root.join(project::versions::VERSION_DETAILS);
    let mut details: project::versions::VersionDetailsFile = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let original = details.comments[2].clone();
    details.comments[2].comment_id = details.comments[0].comment_id.clone();
    fs::write(&path, serde_json::to_vec(&details).unwrap()).unwrap();
    assert!(fixture.get(&[1, 2], true).is_err());
    details.comments[2] = original;
    let (versions, project) = details.comments.split_at_mut(2);
    std::mem::swap(&mut versions[0].version_id, &mut project[0].version_id);
    fs::write(&path, serde_json::to_vec(&details).unwrap()).unwrap();
    assert!(fixture.get(&[1, 2], true).is_err());
}

#[test]
fn rejects_unreviewed_version_names_parents_comments_and_post_review_edits() {
    let mut fixture = Fixture::build(false, true);
    let delivered = fixture.get(&[1, 2], true).unwrap();
    fixture.proposal.history[1].parent = None;
    assert!(fixture.get(&[2, 1], true).is_err());
    fixture.proposal.history[1].parent = Some(2);
    fixture.proposal.history[2].name.push('!');
    assert!(fixture.get(&[1, 2], true).is_err());
    fixture.proposal.history[2].name.pop();
    fixture.proposal.history[0].comment.pop();
    assert!(fixture.get(&[1, 2], true).is_err());
    fixture.proposal.history[0].comment.push(' ');
    let mut p = Project::open(&fixture.root).unwrap();
    p.add_comment(None, "Other", "Unreviewed").unwrap();
    p.close();
    assert!(fixture.get(&[1, 2], true).is_err());
    assert!(delivered.original().is_err());
    let dst = fixture.destination();
    assert!(delivered.install(&dst, "Test", &BTreeMap::new()).is_err());
    assert!(fs::read_dir(dst).unwrap().next().is_none());
}

#[test]
fn version_import_extracts_only_the_reviewed_original() {
    let mut fixture = Fixture::build(true, false);
    fixture.proposal.project_comment = "Source only".into();
    let mut source = Project::open(&fixture.root).unwrap();
    source.add_imported_project_comment("WinOLS", &fixture.proposal.project_comment).unwrap();
    source.close();
    let got = fixture.get(&[], false).unwrap();
    assert_eq!(got.original().unwrap(), fixture.proposal.images[0].bytes);
    assert!(got.conversion().notes.iter().all(|n| !n.contains(&fixture.proposal.project_comment)));
    let p = Project::open_read_only(&fixture.root).unwrap();
    assert_eq!(p.pack_list().count(), 0);
    assert_eq!(p.versions().versions.len(), 1);
}

#[test]
fn project_comment_survives_when_every_version_has_a_comment() {
    let mut fixture = Fixture::build(false, true);
    let mut p = Project::open(&fixture.root).unwrap();
    let child = p.versions().versions[1].version_id.clone();
    fixture.proposal.history[2].comment = "Intermediate".into();
    p.add_imported_comment(&child, "WinOLS", &fixture.proposal.history[2].comment).unwrap();
    p.close();
    let dst = fixture.destination();
    fixture.get(&[1, 2], true).unwrap().install(&dst, "Test", &BTreeMap::new()).unwrap().close();
    let comments = Project::open_read_only(&dst).unwrap().comments().unwrap();
    assert_eq!(comments.len(), 4);
    let project = comments.iter().find(|c| c.version_id.is_none()).unwrap();
    assert_eq!(project.text, fixture.proposal.project_comment);
}

#[test]
fn rejects_a_different_stored_child_or_unreviewed_map_change() {
    let fixture = Fixture::new();
    let mut p = Project::open(&fixture.root).unwrap();
    let mut pack = p.pack_list().next().unwrap().0.clone();
    pack.maps[0].name = "Different".into();
    p.save_pack(pack).unwrap();
    p.close();
    assert!(fixture.get(&[1], true).is_err());

    let fixture = Fixture::new();
    let p = Project::open_read_only(&fixture.root).unwrap();
    let blob = project::blob_file(&p.versions().versions[1].version_id, &p.active_element().element_id);
    fs::write(fixture.root.join(blob), b"broken version").unwrap();
    assert!(fixture.get(&[1], true).is_err());
}

#[test]
fn install_preserves_the_verified_project_ids_and_merges_user_details() {
    let fixture = Fixture::new();
    let got = fixture.get(&[1], true).unwrap();
    assert_eq!(got.original().unwrap(), fixture.proposal.images[0].bytes);
    let original = Project::open_read_only(&fixture.root).unwrap();
    let id = original.manifest().project_id.clone();
    let tree = original.versions().clone();
    drop(original);
    let dst = fixture.destination();
    let p = got.install(&dst, "Workshop", &BTreeMap::from([("model".into(), "Demo".into())])).unwrap();
    assert!(p.is_writable());
    assert_eq!(p.manifest().project_id, id);
    assert_eq!(p.manifest().name, "Workshop");
    assert_eq!(p.manifest().properties["source.make"], "Example");
    assert_eq!(p.manifest().properties["model"], "Demo");
    assert_eq!(p.versions(), &tree);
    assert_eq!(p.pack_list().next().unwrap().0.maps[0].name, "Limit");
    assert_eq!(p.verify_versions().unwrap(), 2);
    assert_eq!(Project::open_read_only(&fixture.root).unwrap().manifest().name, "Provider");
    p.close();
    let reopened = Project::open_read_only(&dst).unwrap();
    assert_eq!(reopened.versions(), &tree);
    assert_eq!(reopened.pack_list().next().unwrap().0.maps[0].factor.to_bits(), SCALE.to_bits());
}

#[test]
fn refuses_extra_children_maps_and_unreviewed_files() {
    let fixture = Fixture::new();
    assert!(fixture.get(&[], true).is_err());
    assert!(fixture.get(&[1], false).is_err());
    assert!(fixture.get(&[1, 1], true).is_err());
    fs::write(fixture.root.join("extra.bin"), b"unrelated").unwrap();
    assert!(fixture.get(&[1], true).is_err());
}

#[test]
fn refuses_a_writer_and_rechecks_edits_before_installing() {
    let fixture = Fixture::new();
    let got = fixture.get(&[1], true).unwrap();
    let mut writer = Project::open(&fixture.root).unwrap();
    assert!(fixture.get(&[1], true).is_err());
    writer.write(0, 0, &[40]).unwrap();
    writer.flush().unwrap();
    writer.close();
    assert!(got.original().is_err());
    let dst = fixture.destination();
    assert!(got.install(&dst, "New", &BTreeMap::new()).is_err());
    assert!(fs::read_dir(dst).unwrap().next().is_none());
}

#[test]
fn verifies_the_retained_input_and_leaves_an_occupied_destination_alone() {
    let fixture = Fixture::new();
    let got = fixture.get(&[1], true).unwrap();
    let input = Project::open_read_only(&fixture.root).unwrap().attachments().unwrap().remove(0);
    let source = fixture.root.join(input.relative_path().unwrap());
    let dst = fixture.destination();
    fs::write(dst.join("keep"), b"mine").unwrap();
    assert!(got.install(&dst, "New", &BTreeMap::new()).is_err());
    assert_eq!(fs::read(dst.join("keep")).unwrap(), b"mine");
    assert!(!dst.join(project::MANIFEST).exists());
    fs::write(source, b"different").unwrap();
    assert!(fixture.get(&[1], true).is_err());
}
