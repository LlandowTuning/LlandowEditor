use super::*;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = crate::project::remove_tree(&self.0);
    }
}

const A: [u8; 12] = [1, 0, 3, 4, 0, 0, 0, 0, 0, 0, 0, 0];
const B: [u8; 12] = [0, 2, 3, 6, 0, 0, 0, 0, 0, 0, 0, 0];

/// A base of zeros with parts A and B: one conflict, at offset 3.
fn parts() -> (Folder, Project, String, String, String) {
    let dir = Folder(std::env::temp_dir().join(format!("le-parts-{}.ltproj", new_id())));
    let mut p = Project::create(&dir.0, "Test", vec![0; 12]).unwrap();
    let base = p.root_version_id().to_owned();
    let a = p.import_version(&base, 0, A.to_vec(), VersionProps::named("A")).unwrap();
    let b = p.import_version(&base, 0, B.to_vec(), VersionProps::named("B")).unwrap();
    (dir, p, base, a, b)
}

/// Build from A and B, taking B at the conflict.
fn define(p: &mut Project, base: &str, a: &str, b: &str) -> (String, MergeReview) {
    let mut build = p.preview_parts(base, &[a.to_owned(), b.to_owned()]).unwrap();
    assert!(!build.advance(p).unwrap());
    let plan = build.current_mut().unwrap();
    let conflict = plan.conflicts()[0];
    plan.resolve(conflict, MergeChoice::B).unwrap();
    assert!(build.advance(p).unwrap());
    let review = build.preflight(p).unwrap();
    let id = p.save_parts_version(&build, "A + B", &review).unwrap();
    (id, review)
}

/// Change one byte of a saved version in place, as "Overwrite" does.
fn overwrite(p: &mut Project, id: &str, at: u64, value: u8) {
    let previous = p.versions().working_base_version_id.clone();
    p.switch_working_copy(id).unwrap();
    p.write(0, at, &[value]).unwrap();
    p.overwrite_working_version().unwrap();
    p.switch_working_copy(&previous).unwrap();
}

/// What Combine makes of A and B by hand, taking B at every conflict.
fn combined_by_hand(p: &mut Project, base: &str, a: &str, b: &str) -> Vec<u8> {
    let mut plan = p.preview_merge(base, a, b, MergeOp::Union).unwrap();
    for i in plan.conflicts().to_vec() {
        plan.resolve(i, MergeChoice::B).unwrap();
    }
    let id = p.save_merge(&plan, "By hand").unwrap();
    p.rebuild_version(&id, 0).unwrap()
}

#[test]
fn a_rebuild_gives_the_bytes_of_a_hand_made_combine_and_uses_the_saved_choice_again() {
    let (dir, mut p, base, a, b) = parts();
    let (id, _) = define(&mut p, &base, &a, &b);
    assert_eq!(p.rebuild_version(&id, 0).unwrap(), combined_by_hand(&mut p, &base, &a, &b));
    assert!(p.parts_status(&id).unwrap().up_to_date());

    // A part changes: marked out of date, and nothing is rebuilt by itself.
    overwrite(&mut p, &a, 8, 9);
    assert_eq!(p.parts_status(&id).unwrap().changed, ["A"]);
    assert_eq!(p.rebuild_version(&id, 0).unwrap(), [1, 2, 3, 6, 0, 0, 0, 0, 0, 0, 0, 0]);

    let working = p.versions().working_base_version_id.clone();
    let count = p.versions().versions.len();
    let mut build = p.preview_rebuild(&id).unwrap();
    assert!(build.advance(&p).unwrap(), "the saved choice answers the old conflict");
    assert_eq!(build.reused(), 1);
    let review = build.preflight(&p).unwrap();
    p.rebuild_from_parts(&build, &review).unwrap();
    assert_eq!(p.rebuild_version(&id, 0).unwrap(), [1, 2, 3, 6, 0, 0, 0, 0, 9, 0, 0, 0]);
    assert!(p.parts_status(&id).unwrap().up_to_date());
    // The same version, and the working copy where it was with no draft left behind.
    assert_eq!(p.versions().versions.len(), count);
    assert_eq!(p.draft_versions(), [working]);
    assert!(!p.has_unsaved_edits());
    assert_eq!(p.rebuild_version(&id, 0).unwrap(), combined_by_hand(&mut p, &base, &a, &b));
    drop(p);
    let p = Project::open(&dir.0).unwrap();
    assert_eq!(p.rebuild_version(&id, 0).unwrap(), [1, 2, 3, 6, 0, 0, 0, 0, 9, 0, 0, 0]);
    p.verify_versions().unwrap();
}

#[test]
fn a_new_conflict_or_a_deleted_part_stops_and_leaves_the_old_image() {
    let (_dir, mut p, base, a, b) = parts();
    let (id, old_review) = define(&mut p, &base, &a, &b);
    let before = p.rebuild_version(&id, 0).unwrap();

    // B now holds another value where the choice was made: asked again, not guessed.
    overwrite(&mut p, &b, 3, 7);
    let mut build = p.preview_rebuild(&id).unwrap();
    assert!(!build.advance(&p).unwrap());
    assert_eq!((build.reused(), build.current().unwrap().unresolved()), (0, 1));
    assert!(build.preflight(&p).is_err());
    assert!(p.rebuild_from_parts(&build, &old_review).unwrap_err().to_string().contains("Resolve every conflict"));
    assert_eq!(p.rebuild_version(&id, 0).unwrap(), before);

    // An automatic decision is asked too when it falls where a saved choice no longer fits.
    overwrite(&mut p, &b, 3, 4);
    let mut build = p.preview_rebuild(&id).unwrap();
    assert!(!build.advance(&p).unwrap(), "A and B now agree at 3, but the choice was made for other bytes");
    let plan = build.current_mut().unwrap();
    let asked = plan.conflicts()[0];
    assert_eq!((plan.ranges()[asked].kind, plan.ranges()[asked].offsets.clone()), (MergeKind::Identical, 2..4));
    plan.resolve(asked, MergeChoice::A).unwrap();
    assert!(build.advance(&p).unwrap());
    let review = build.preflight(&p).unwrap();
    p.rebuild_from_parts(&build, &review).unwrap();
    let rebuilt = p.rebuild_version(&id, 0).unwrap();
    assert_eq!(rebuilt, [1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 0]);

    p.delete_version(&a).unwrap();
    assert_eq!(p.parts_status(&id).unwrap().missing, ["A"]);
    let why = p.preview_rebuild(&id).err().unwrap().to_string();
    assert!(why.contains("The part “A” was deleted") && why.contains("Its image is unchanged"), "{why}");
    assert_eq!(p.rebuild_version(&id, 0).unwrap(), rebuilt);
}

#[test]
fn a_version_built_from_parts_takes_no_edits_until_it_is_detached() {
    let (_dir, mut p, base, a, b) = parts();
    let (id, _) = define(&mut p, &base, &a, &b);
    assert!(p.edit_lock().is_none(), "the working copy is on another version");
    p.switch_working_copy(&id).unwrap();
    let patch = Patch { offset: 0, before: vec![1], after: vec![5] };
    for refused in [p.write(0, 0, &[5]), p.write_batch(0, std::slice::from_ref(&patch))] {
        assert!(refused.unwrap_err().to_string().contains("rebuilt from its parts"));
    }
    assert!(p.overwrite_unavailable().unwrap().contains("rebuilt from its parts"));
    assert!(p.overwrite_working_version().is_err());
    assert_eq!(p.working(0).unwrap()[0], 1);
    assert!(!p.has_unsaved_edits());

    // A list this build cannot read still protects the version, and is not rebuilt from.
    let record = p.versions.versions.iter_mut().find(|v| v.version_id == id).unwrap().extra.insert(BUILT_FROM_PARTS.into(), 7.into());
    assert!(p.write(0, 0, &[5]).is_err());
    assert!(p.parts_status(&id).unwrap().unreadable.is_some());
    assert!(p.preview_rebuild(&id).is_err());
    p.versions.versions.iter_mut().find(|v| v.version_id == id).unwrap().extra.insert(BUILT_FROM_PARTS.into(), record.unwrap());

    p.detach_from_parts(&id).unwrap();
    assert!(p.parts_status(&id).is_none() && p.edit_lock().is_none());
    assert_eq!(p.version(&id).unwrap().notes, "Detached from its parts: A + B on Original.");
    p.write_batch(0, &[patch]).unwrap();
    assert_eq!(p.working(0).unwrap()[0], 5);
    assert!(p.detach_from_parts(&id).is_err());
}

#[test]
fn the_list_of_parts_round_trips_and_a_version_without_one_reads_as_before() {
    let (dir, mut p, base, a, b) = parts();
    // A third part that disagrees with A at offset 0: asked while it is added.
    let c = p.import_version(&base, 0, vec![8, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0], VersionProps::named("C")).unwrap();
    let mut build = p.preview_parts(&base, &[a.clone(), b.clone(), c.clone()]).unwrap();
    while !build.advance(&p).unwrap() {
        let plan = build.current_mut().unwrap();
        let conflict = plan.conflicts()[0];
        plan.resolve(conflict, MergeChoice::B).unwrap();
    }
    assert_eq!(build.adding(), Some(2));
    let review = build.preflight(&p).unwrap();
    let id = p.save_parts_version(&build, "A + B + C", &review).unwrap();
    assert_eq!(p.rebuild_version(&id, 0).unwrap(), [8, 2, 3, 6, 0, 5, 0, 0, 0, 0, 0, 0]);
    // A key of a later editor inside the list stays through a rebuild.
    p.versions.versions.iter_mut().find(|v| v.version_id == id).unwrap().extra.get_mut(BUILT_FROM_PARTS).unwrap()["later"] = 1.into();
    let mut again = p.preview_rebuild(&id).unwrap();
    assert!(again.advance(&p).unwrap());
    assert_eq!(again.reused(), 2);
    let review = again.preflight(&p).unwrap();
    p.rebuild_from_parts(&again, &review).unwrap();
    let recipe = p.version(&id).unwrap().parts_recipe().unwrap().unwrap();
    drop(p);

    let p = Project::open(&dir.0).unwrap();
    let version = p.version(&id).unwrap();
    assert_eq!(version.parts_recipe().unwrap().unwrap(), recipe);
    assert_eq!(recipe.extra["later"], 1);
    assert_eq!(recipe.base.version_id, base);
    assert_eq!(recipe.parts.iter().map(|part| part.name.as_str()).collect::<Vec<_>>(), ["A", "B", "C"]);
    assert_eq!(recipe.result[&p.manifest().elements[0].element_id], version.elements.values().next().unwrap().sha256);
    assert_eq!(
        recipe.choices.iter().map(|c| (c.part, c.start, c.end, c.take)).collect::<Vec<_>>(),
        [(1, 3, 4, MergeChoice::B), (2, 0, 1, MergeChoice::B)]
    );
    // Versions written before the key existed have none and are not protected.
    for ordinary in [&base, &a, &b, &c] {
        let v = p.version(ordinary).unwrap();
        assert!(!v.is_built_from_parts() && v.parts_recipe().is_none() && p.parts_status(ordinary).is_none());
    }

    // The example of the specification is read by the same types and written back as it was.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/ltproj/examples/built-from-parts.versions.json");
    let text = fs::read(&path).unwrap();
    let example: crate::project::VersionsFile = serde_json::from_slice(&text).unwrap();
    let built = example.versions.iter().find(|v| v.is_built_from_parts()).unwrap();
    let list = built.parts_recipe().unwrap().unwrap();
    assert_eq!((list.parts.len(), list.choices.len()), (2, 1));
    assert_eq!(serde_json::to_value(&example).unwrap(), serde_json::from_slice::<serde_json::Value>(&text).unwrap());
}
