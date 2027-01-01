use super::*;

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("le-merge-{}.ltproj", new_id())))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = crate::project::remove_tree(&self.0);
    }
}

fn branches() -> (Folder, Project, String, String, String) {
    let dir = Folder::new();
    let mut p = Project::create(&dir.0, "Test", vec![0; 9]).unwrap();
    let base = p.root_version_id().to_owned();
    let a = p.import_version(&base, 0, vec![1, 0, 3, 4, 5, 0, 7, 0, 9], VersionProps::named("A")).unwrap();
    let b = p.import_version(&base, 0, vec![0, 2, 3, 6, 7, 0, 8, 0, 9], VersionProps::named("B")).unwrap();
    (dir, p, base, a, b)
}

#[test]
fn all_operations_are_byte_exact_with_independent_conflict_choices() {
    let (dir, mut p, base, a, b) = branches();
    p.set_original(&b).unwrap();
    let mut outputs = Vec::new();
    for (op, expected) in [
        (MergeOp::Union, [1, 2, 3, 6, 7, 0, 7, 0, 9]),
        (MergeOp::Subtract, [1, 0, 0, 6, 7, 0, 7, 0, 0]),
        (MergeOp::Intersection, [0, 0, 3, 6, 7, 0, 7, 0, 9]),
    ] {
        let mut plan = p.preview_merge(&base, &a, &b, op).unwrap();
        assert_eq!(plan.unresolved(), 2);
        assert!(plan.resolve(plan.ranges().len(), MergeChoice::Base).is_err());
        let first = plan.conflicts()[0];
        let second = plan.conflicts()[1];
        assert_eq!(plan.ranges()[first].offsets, 3..5);
        assert_eq!(plan.ranges()[second].offsets, 6..7);
        assert_eq!(plan.bytes(first, MergeChoice::A).unwrap(), &[4, 5]);
        assert_eq!(plan.bytes(first, MergeChoice::B).unwrap(), &[6, 7]);
        plan.resolve(first, MergeChoice::Base).unwrap();
        assert!(p.save_merge(&plan, "Combined").is_err());
        plan.resolve(first, MergeChoice::B).unwrap();
        plan.resolve(second, MergeChoice::A).unwrap();
        assert_eq!(plan.changed_bytes(), expected.iter().filter(|&&v| v != 0).count());
        let id = p.save_merge(&plan, "Combined").unwrap();
        assert!(p.save_merge(&plan, "Stale").is_err());
        outputs.push((id, expected));
    }
    drop(p);
    let p = Project::open(&dir.0).unwrap();
    for (id, expected) in outputs {
        assert_eq!(p.rebuild_version(&id, 0).unwrap(), expected);
        let version = p.version(&id).unwrap();
        assert_eq!(version.parent_id.as_ref(), Some(&base));
        assert_eq!(version.extra["versionMerge"]["a"]["versionId"], a);
        assert_eq!(version.extra["versionMerge"]["choicesByElementStartEndExclusive"][0], serde_json::json!([0, 3, 5, "B"]));
    }
    assert_eq!(p.versions().original_version_id, b);
    assert_eq!(p.verify_versions().unwrap(), 6);
}

#[test]
fn saved_sources_only_and_both_live_drafts_survive_even_after_reopen() {
    let (dir, mut p, base, a, b) = branches();
    p.switch_working_copy(&a).unwrap();
    p.write(0, 0, &[42]).unwrap();
    p.activate_draft(&b).unwrap();
    p.write(0, 1, &[57]).unwrap();
    let mut plan = p.preview_merge(&base, &a, &b, MergeOp::Union).unwrap();
    for i in plan.conflicts().to_vec() {
        plan.resolve(i, MergeChoice::Base).unwrap();
    }
    let child = p.save_merge(&plan, "Saved only").unwrap();
    assert_eq!(p.versions().working_base_version_id, b);
    assert_eq!(p.working(0).unwrap()[1], 57);
    p.flush().unwrap();
    drop(p);
    let mut p = Project::open(&dir.0).unwrap();
    assert_eq!(p.rebuild_version(&child, 0).unwrap(), [1, 2, 3, 0, 0, 0, 0, 0, 9]);
    p.activate_draft(&a).unwrap();
    assert_eq!(p.working(0).unwrap()[0], 42);
    assert_eq!(p.version_bytes(&a, 0).unwrap()[0], 1);
    p.activate_draft(&b).unwrap();
    assert_eq!(p.working(0).unwrap()[1], 57);
    assert_eq!(p.version_bytes(&b, 0).unwrap()[1], 2);
}

#[test]
fn invalid_ancestry_and_changed_or_damaged_inputs_do_not_publish() {
    let (dir, mut p, base, a, b) = branches();
    let c = p.import_version(&a, 0, vec![0; 9], VersionProps::named("C")).unwrap();
    assert_eq!(p.merge_bases(&a, &c).unwrap(), [a.clone(), base.clone()]);
    assert!(p.preview_merge(&b, &a, &c, MergeOp::Union).is_err());
    assert!(p.merge_bases(&a, &a).is_err());
    assert!(p.merge_bases(&a, "nonexistent").is_err());
    p.switch_working_copy(&c).unwrap();
    let plan = p.preview_merge(&base, &a, &c, MergeOp::Union).unwrap();
    p.write(0, 1, &[24]).unwrap();
    p.overwrite_working_version().unwrap();
    assert!(!plan.is_current(&p));
    assert!(p.save_merge(&plan, "Stale").is_err());
    let plan = p.preview_merge(&base, &a, &c, MergeOp::Union).unwrap();
    let eid = &p.manifest().elements[0].element_id;
    fs::write(dir.0.join(blob_file(&c, eid)), b"invalid").unwrap();
    assert!(p.save_merge(&plan, "Damaged").is_err());
    assert_eq!(p.versions().versions.len(), 4);
}

#[test]
fn same_offset_in_distinct_elements_is_independent() {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap() {
            let entry = e.unwrap();
            let dest = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &dest);
            } else {
                fs::copy(entry.path(), dest).unwrap();
            }
        }
    }
    let dir = Folder::new();
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/two-elements.ltproj"), &dir.0);
    let mut p = Project::open(&dir.0).unwrap();
    let base = p.root_version_id().to_string();
    let mut flash = p.working(0).unwrap().to_vec();
    let mut eeprom = p.working(1).unwrap().to_vec();
    flash[21] ^= 1;
    eeprom[21] ^= 2;
    let a = p.import_version(&base, 0, flash.clone(), VersionProps::named("A")).unwrap();
    let b = p.import_version(&base, 1, eeprom.clone(), VersionProps::named("B")).unwrap();
    let plan = p.preview_merge(&base, &a, &b, MergeOp::Union).unwrap();
    assert_eq!(plan.changed_bytes(), 2);
    assert_eq!(plan.unresolved(), 0);
    let result = p.save_merge(&plan, "Both elements").unwrap();
    assert_eq!(p.rebuild_version(&result, 0).unwrap(), flash);
    assert_eq!(p.rebuild_version(&result, 1).unwrap(), eeprom);
}

fn defined_branches(
    base_bytes: Vec<u8>,
    a_bytes: Vec<u8>,
    b_bytes: Vec<u8>,
    maps: impl FnOnce(&str) -> Vec<crate::maps::MapDef>,
) -> (Folder, Project, String, String, String) {
    let dir = Folder::new();
    let mut p = Project::create(&dir.0, "Test", base_bytes).unwrap();
    let mut pack = crate::maps::Pack::new("Calibration", crate::maps::Origin::User);
    pack.maps = maps(&p.active_element().element_id);
    p.save_pack(pack).unwrap();
    let base = p.root_version_id().to_owned();
    let a = p.import_version(&base, 0, a_bytes, VersionProps::named("A")).unwrap();
    let b = p.import_version(&base, 0, b_bytes, VersionProps::named("B")).unwrap();
    (dir, p, base, a, b)
}

#[test]
fn conflicting_bytes_of_a_known_word_require_one_field_decision() {
    let (_dir, mut p, base, a, b) = defined_branches(vec![1, 2], vec![2, 2], vec![1, 3], |id| {
        let mut word = crate::maps::MapDef::new("Torque", id, 0, 1, 1, crate::DataMode::U16HiLo);
        word.unit = "Nm".into();
        vec![word]
    });
    for operation in [MergeOp::Union, MergeOp::Intersection, MergeOp::Subtract] {
        let mut plan = p.preview_merge(&base, &a, &b, operation).unwrap();
        assert_eq!(plan.conflicts(), &[0]);
        assert!(p.save_merge(&plan, "Unresolved").is_err());
        assert_eq!(plan.ranges()[0].offsets, 0..2);
        assert_eq!(plan.field_values(&p, 0).next().unwrap(), ["Torque · R1 C1 · Nm", "258", "514", "259", "Choose source"]);
        for (from, value) in [(MergeChoice::A, [2, 2]), (MergeChoice::Base, [1, 2]), (MergeChoice::B, [1, 3])] {
            plan.resolve(0, from).unwrap();
            assert_eq!(plan.proposed_bytes(0), Some(value.as_slice()));
            assert_eq!(plan.changed_bytes(), usize::from(from != MergeChoice::Base));
        }
        assert_eq!(plan.field_values(&p, 0).next().unwrap()[4], "259");
        let child = p.save_merge(&plan, "Selected").unwrap();
        assert_eq!(p.rebuild_version(&child, 0).unwrap(), [1, 3]);
    }
}

#[test]
fn separate_fields_in_one_byte_combine_and_unknown_bits_remain_independent() {
    use crate::maps::{BitField, MapDef};
    for both_defined in [true, false] {
        let (_dir, mut p, base, a, b) = defined_branches(vec![0], vec![0x30], vec![0x06], |id| {
            let mut hi = MapDef::new("High", id, 0, 1, 1, crate::DataMode::U8);
            hi.bits = Some(BitField { offset: 4, width: 4 });
            let mut lo = MapDef::new("Low", id, 0, 1, 1, crate::DataMode::U8);
            lo.bits = Some(BitField { offset: 0, width: 4 });
            if both_defined { vec![hi, lo] } else { vec![hi] }
        });
        for (op, expected) in [(MergeOp::Union, 0x36), (MergeOp::Subtract, 0x30), (MergeOp::Intersection, 0)] {
            let plan = p.preview_merge(&base, &a, &b, op).unwrap();
            assert_eq!(plan.ranges().len(), 2);
            assert_eq!(plan.unresolved(), 0);
            assert_eq!(plan.changed_bytes(), usize::from(expected != 0));
            let child = p.save_merge(&plan, "Packed").unwrap();
            assert_eq!(p.rebuild_version(&child, 0).unwrap(), [expected]);
        }
    }
}

#[test]
fn cross_byte_bitfield_chooses_only_its_own_bits_for_each_byte_order() {
    use crate::maps::{BitField, MapDef};
    for mode in [crate::DataMode::U16LoHi, crate::DataMode::U16HiLo] {
        let bytes = |v| {
            let mut b = vec![0; 2];
            mode.encode(v, &mut b);
            b
        };
        let (_dir, mut p, base, a, b) = defined_branches(bytes(0), bytes(0x011), bytes(0x1100), |id| {
            let mut m = MapDef::new("Middle", id, 0, 1, 1, mode);
            m.bits = Some(BitField { offset: 4, width: 8 });
            vec![m]
        });
        let mut plan = p.preview_merge(&base, &a, &b, MergeOp::Union).unwrap();
        assert_eq!(plan.unresolved(), 1);
        let ci = plan.conflicts()[0];
        assert_eq!(plan.ranges()[ci].masks().unwrap(), bytes(0x0ff0));
        plan.resolve(ci, MergeChoice::A).unwrap();
        assert_eq!(plan.proposed_bytes(ci).unwrap(), bytes(0x1011));
        assert_eq!(plan.changed_bytes(), 2);
        plan.resolve(ci, MergeChoice::Base).unwrap();
        assert_eq!(plan.proposed_bytes(ci).unwrap(), bytes(0x1001));
        assert_eq!(plan.changed_bytes(), 2);
        let child = p.save_merge(&plan, "Masked").unwrap();
        assert_eq!(p.rebuild_version(&child, 0).unwrap(), bytes(0x1001));
        assert_eq!(p.version(&child).unwrap().extra["versionMerge"]["maskBytesByChoice"]["0"], serde_json::json!(bytes(0x0ff0)));
    }
}

#[test]
fn strided_shared_axis_is_reviewed_once_and_padding_stays_raw() {
    use crate::maps::{AxisSource, MapDef};
    let (_dir, mut p, base, a, b) =
        defined_branches(vec![0; 10], vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 0], vec![0, 1, 3, 0, 0, 0, 0, 0, 0, 0], |id| {
            [("First", 6), ("Second", 8)]
                .into_iter()
                .map(|(name, addr)| {
                    let mut m = MapDef::new(name, id, addr, 2, 1, crate::DataMode::U8);
                    m.x_axis.unit = "rpm".into();
                    m.x_axis.source = AxisSource::Memory {
                        address: 0,
                        storage: crate::DataMode::U16HiLo,
                        signed: false,
                        factor: 2.,
                        offset: 0.,
                        formula: None,
                    };
                    m.x_axis.stride = 1;
                    m
                })
                .collect()
        });
    let mut plan = p.preview_merge(&base, &a, &b, MergeOp::Union).unwrap();
    assert_eq!(plan.conflicts(), &[0]);
    assert_eq!(plan.ranges()[0].offsets, 0..2);
    assert_eq!(plan.ranges()[1].offsets, 2..3);
    assert_eq!(plan.field_values(&p, 0).count(), 2);
    for alias in ["First · X axis 1 · rpm", "Second · X axis 1 · rpm"] {
        assert!(plan.field_values(&p, 0).any(|row| row == [alias, "0", "512", "2", "Choose source"]));
    }
    plan.resolve(0, MergeChoice::A).unwrap();
    let child = p.save_merge(&plan, "Axes").unwrap();
    assert_eq!(&p.rebuild_version(&child, 0).unwrap()[..3], &[1, 0, 3]);
}

#[test]
fn changing_enabled_definitions_invalidates_the_pending_merge() {
    let (_dir, mut p, base, a, b) = defined_branches(vec![1, 2], vec![2, 2], vec![1, 3], |id| {
        vec![crate::maps::MapDef::new("Word", id, 0, 1, 1, crate::DataMode::U16HiLo)]
    });
    let id = p.pack_list().next().unwrap().0.pack_id.clone();
    p.set_pack_enabled(&id, false).unwrap();
    let raw = p.preview_merge(&base, &a, &b, MergeOp::Union).unwrap();
    assert_eq!(raw.unresolved(), 0);
    p.set_pack_enabled(&id, true).unwrap();
    assert!(!raw.is_current(&p));
    assert!(p.save_merge(&raw, "Stale").is_err());
    assert_eq!(p.preview_merge(&base, &a, &b, MergeOp::Union).unwrap().unresolved(), 1);
}

#[test]
fn version_folders_leave_the_entire_branch_graph_unchanged() {
    let (dir, mut p, _base, a, b) = branches();
    let versions = p.versions().clone();
    let bases = p.merge_bases(&a, &b).unwrap();
    p.move_to_version_folder(&a, "Review").unwrap();
    p.move_to_version_folder(&b, "Review").unwrap();
    assert!(p.remove_version_folder("Review").is_err());
    p.close();
    let mut p = Project::open(&dir.0).unwrap();
    assert_eq!(p.version_details().unwrap().folders["Review"].len(), 2);
    assert_eq!(p.merge_bases(&a, &b).unwrap(), bases);
    for id in [&a, &b] {
        p.move_to_version_folder(id, "").unwrap();
    }
    p.remove_version_folder("Review").unwrap();
    assert!(p.version_details().unwrap().folders.is_empty());
    assert_eq!(p.versions(), &versions);
    assert_eq!(p.merge_bases(&a, &b).unwrap(), bases);
}

#[test]
fn cumulative_axes_require_one_source_including_shared_aliases_and_excluding_padding() {
    use crate::DataMode::U8;
    use crate::maps::{AxisEncoding, AxisSource, MapDef};
    for encoding in [AxisEncoding::Add, AxisEncoding::Subtract] {
        let image = |v: [u8; 3], pad| vec![v[0], pad, v[1], 0, v[2], 1, 2, 3, 4, 5, 6];
        let (_dir, mut p, base, a, b) = defined_branches(image([100, 20, 30], 0), image([105, 15, 30], 0), image([100, 15, 35], 9), |id| {
            [("First", 5), ("Alias", 8)]
                .into_iter()
                .map(|(name, at)| {
                    let mut m = MapDef::new(name, id, at, 3, 1, U8);
                    m.x_axis.source = AxisSource::Memory { address: 0, storage: U8, signed: false, factor: 1., offset: 0., formula: None };
                    m.x_axis.stride = 1;
                    m.x_axis.encoding = encoding;
                    m
                })
                .collect()
        });
        let mut plan = p.preview_merge(&base, &a, &b, MergeOp::Union).unwrap();
        assert_eq!(plan.conflicts(), &[0]);
        assert_eq!(plan.ranges()[0].masks().unwrap(), &[255, 0, 255, 0, 255]);
        assert_eq!(plan.field_values(&p, 0).count(), 6);
        assert!(p.save_merge(&plan, "Pending").is_err());
        plan.resolve(0, MergeChoice::A).unwrap();
        if encoding == AxisEncoding::Add {
            assert_eq!(plan.field_values(&p, 0).nth(2).unwrap()[4], "150");
        }
        let child = p.save_merge(&plan, "Resolved").unwrap();
        assert_eq!(p.rebuild_version(&child, 0).unwrap(), image([105, 15, 30], 9));
    }
}

#[test]
fn reviewed_candidate_requires_a_flagged_draft_and_refuses_stale_results() {
    use crate::checksum::{Algorithm, Block, ChecksumsFile, Order, Storage};
    let (_dir, mut p, base, a, b) = defined_branches(vec![0; 8], vec![1, 0, 0, 0, 1, 0, 0, 0], vec![0, 0, 1, 0, 1, 0, 0, 0], |_| vec![]);
    let mut file = ChecksumsFile::new();
    file.blocks.push(Block::new(
        "Test",
        Algorithm::MULTIPOINT,
        vec![0..4],
        Storage { offset: 4, order: Order::Little, with_complement: false },
    ));
    crate::project::checksums::save(p.root(), &file).unwrap();
    let mut plan = p.preview_merge(&base, &a, &b, MergeOp::Union).unwrap();
    let report = plan.preflight(&p).unwrap();
    assert_eq!(plan.unresolved(), 0);
    assert!(report.needs_draft());
    assert!(p.save_merge(&plan, "Unsafe").is_err());
    plan.resolve(0, MergeChoice::Base).unwrap();
    assert!(!plan.preflight(&p).unwrap().needs_draft());
    assert!(p.save_reviewed_merge(&plan, "Stale", &report).is_err());
    plan.resolve(0, MergeChoice::A).unwrap();
    let id = p.save_reviewed_merge(&plan, "Reviewed", &report).unwrap();
    assert_eq!(p.version(&id).unwrap().state, "Draft");
    assert_eq!(p.version(&id).unwrap().extra["versionMerge"]["preflight"]["draft"], true);
    assert_eq!(p.rebuild_version(&a, 0).unwrap(), [1, 0, 0, 0, 1, 0, 0, 0]);
    assert_eq!(p.rebuild_version(&b, 0).unwrap(), [0, 0, 1, 0, 1, 0, 0, 0]);
}

#[test]
fn selective_map_review_includes_shared_axes_and_records_exclusions() {
    use crate::DataMode::U8;
    use crate::maps::{AxisSource, MapDef};
    let (_dir, mut p, base, a, b) =
        defined_branches(vec![1, 4, 1, 1, 1, 1, 1], vec![2, 4, 5, 6, 1, 1, 7], vec![1, 4, 1, 1, 3, 4, 1], |id| {
            let mut maps: Vec<_> = [("First", 2), ("Peer", 4)]
                .into_iter()
                .map(|(name, at)| {
                    let mut m = MapDef::new(name, id, at, 2, 1, U8);
                    m.x_axis.source = AxisSource::Memory { address: 0, storage: U8, signed: false, factor: 1., offset: 0., formula: None };
                    m
                })
                .collect();
            maps.push(MapDef::new("Unrelated", id, 6, 1, 1, U8));
            maps
        });
    let mut plan = p.preview_merge(&base, &a, &b, MergeOp::Union).unwrap();
    let scope = plan.map_scope(&p, 1).unwrap();
    assert_eq!(scope.related, ["Calibration / Peer"]);
    assert_eq!(scope.len(), 3);
    plan.resolve_map(&p, 1, MergeChoice::Base).unwrap();
    assert_eq!(plan.changed_bytes(), 3);
    plan.resolve_map(&p, 1, MergeChoice::A).unwrap();
    plan.resolve(5, MergeChoice::Base).unwrap();
    let id = p.save_merge(&plan, "Selective").unwrap();
    assert_eq!(p.rebuild_version(&id, 0).unwrap(), [2, 4, 5, 6, 3, 4, 1]);
    let merge = &p.version(&id).unwrap().extra["versionMerge"];
    assert_eq!(merge["overrideChoices"], serde_json::json!([0]));
    assert_eq!(merge["mapDecisions"][2]["name"], "Unrelated");
    assert_eq!(merge["mapDecisions"][2]["base"], 1);
}
