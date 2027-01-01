//! Compare a live editor with the read-only snapshot of a saved version.
//! The two grids have independent references, views and differences.
use super::*;
use crate::compare::side::{Reference, Source};

#[derive(PartialEq)]
pub(super) enum RefKey {
    None(u64),
    Original(String),
    Version(String),
    OtherSide { shift: i64, other_revision: u64, unmatched_revision: Option<u64> },
}

impl RefKey {
    fn current(reference: &Reference, project: &Project, own: &Image, other: &Image, shift: i64) -> Self {
        match reference {
            Reference::None => Self::None(own.revision()),
            Reference::Original => Self::Original(project.versions().original_version_id.clone()),
            Reference::Version(id) => Self::Version(id.clone()),
            // Repeated steps can merge into one undo record. Use the revision
            // of the bytes, including our own where the two files don't overlap.
            Reference::OtherSide => Self::OtherSide {
                shift,
                other_revision: other.revision(),
                unmatched_revision: (shift != 0 || own.len() > other.len()).then(|| own.revision()),
            },
        }
    }
}

/// A reference as it was last put into a hex view: what it was and which
/// version was the Original then.
pub(super) type AppliedReference = (RefKey, String);

/// The bytes a side is measured against, whether differences from them are
/// shown, and what to tell the operator when the reference could not be used.
fn measured_against(
    reference: &Reference,
    of: &Project,
    own: &HexGrid,
    other: &Image,
    shift: i64,
    letter: &str,
) -> (Vec<u8>, bool, Option<String>) {
    let bytes = own.image.data();
    let baseline = match reference {
        Reference::None => Ok(bytes.to_vec()),
        Reference::Original => Ok(of.original(own.element_index).map(<[u8]>::to_vec).unwrap_or_else(|| bytes.to_vec())),
        Reference::Version(id) => of.version_bytes(id, own.element_index).map(|b| b.to_vec()).map_err(|e| e.to_string()),
        Reference::OtherSide => Ok(crate::compare::common::lined_up(bytes, other.data(), shift)),
    };
    match baseline {
        Ok(b) if b.len() == bytes.len() => (b, !matches!(reference, Reference::None), None),
        Ok(_) => (bytes.to_vec(), false, Some(format!("Side {letter}'s reference is another length; it is measured against nothing."))),
        Err(e) => (bytes.to_vec(), false, Some(format!("Side {letter}'s reference could not be read: {e}"))),
    }
}

/// The side of a comparison that is a version of a project, not a window:
/// its bytes in a hex view of its own, which the compare window reads.
pub(super) struct Shadow {
    /// The window that is comparing with it.
    pub(super) owner: u64,
    pub(super) grid: HexGrid,
    pub(super) plot: Plot2D,
    pub(super) title: String,
    pub(super) key: (Source, Option<String>),
    /// The references as last put into the owner's hex view and this one.
    refs: [Option<(RefKey, String)>; 2],
}

impl Windows {
    /// Start comparing window `from` with the version its "Compare with"
    /// window holds as side B.
    pub(super) fn link_shadow(&mut self, from: u64) {
        // Another version chosen while comparing with one: the same comparison goes on.
        if self.shadow.as_ref().is_some_and(|s| s.owner == from) && self.link.is_some() {
            self.compare_window.get_or_insert_with(Default::default).open = true;
            return;
        }
        self.unlink();
        let layout = self.first.settings.compare_window.clone();
        let Some(app) = self.app(from) else { return };
        let Some(side) = app.compare.side_b.as_ref() else { return };
        let mut grid = HexGrid::new(Image::new(side.bytes.clone()));
        grid.element_index = side.project.as_ref().map_or(app.grid.element_index, Project::active_index);
        grid.colours = app.grid.colours;
        grid.set_view(app.grid.view.clone());
        grid.set_columns(app.grid.columns);
        // This key is already current on the first sync. Load an external
        // version's own definitions now, before the first comparison frame.
        if let Some(other) = side.project.as_ref() {
            crate::maps_ui::set_map_bands(Some(other), &mut grid, app.maps.controls.show_ids);
        }
        let window = crate::compare::link_window::CompareWindow::with_layout(layout, &app.maps.controls);
        let shadow = Shadow {
            owner: from,
            grid,
            plot: Plot2D::default(),
            title: side.title(),
            key: (side.source.clone(), side.version_id.clone()),
            refs: [None, None],
        };
        self.shadow = Some(shadow);
        self.link = Some(crate::compare::link::Link::new(from, SHADOW));
        self.compare_window = Some(window);
    }

    /// Keep the version being compared with as its window's "Compare with"
    /// has it: its bytes, its maps, and what each side is measured against.
    /// `false` when that comparison has ended.
    pub(super) fn sync_shadow(&mut self) -> bool {
        let Some(shadow) = self.shadow.as_mut() else { return false };
        let app = if shadow.owner == 0 {
            Some(&mut self.first)
        } else {
            self.others.iter_mut().find(|o| o.id == shadow.owner).map(|o| &mut o.app)
        };
        let Some(app) = app else { return false };
        let (Some(side), Some(project)) = (
            app.compare.side_b.as_ref(),
            app.project.as_ref().or_else(|| app.session.document.as_ref().and_then(|d| self.projects.get(&d.root))),
        ) else {
            return false;
        };
        let key = (side.source.clone(), side.version_id.clone());
        let index = side.project.as_ref().map_or(app.grid.element_index, Project::active_index);
        if shadow.key != key || shadow.grid.element_index != index {
            shadow.grid.element_index = index;
            shadow.grid.reload(side.bytes.clone(), side.bytes.clone());
            shadow.title = side.title();
            shadow.key = key;
            shadow.refs = [None, None];
            // A version of another project: that project's maps, read once (it does not change here).
            if side.source != Source::ThisProject {
                crate::maps_ui::set_map_bands(Some(side.project(project)), &mut shadow.grid, app.maps.controls.show_ids);
            }
        }
        shadow.grid.colours = app.grid.colours;
        shadow.grid.shading = app.grid.shading;
        shadow.grid.steps_original_only = app.grid.steps_original_only;
        // A version of the same project has the project's maps.
        if side.source == Source::ThisProject && shadow.grid.map_labels != app.grid.map_labels {
            shadow.grid.map_bands = app.grid.map_bands.clone();
            shadow.grid.map_labels = app.grid.map_labels.clone();
            shadow.grid.potential_bands = app.grid.potential_bands.clone();
        }
        let offset = self.link.as_ref().map_or(0, |l| if l.windows[0] == SHADOW { -l.offset } else { l.offset });
        let mut problem = None;
        let mut changed = false;
        for i in 0..2 {
            let (reference, of, shift) =
                if i == 0 { (&app.compare.a_reference, project, offset) } else { (&side.reference, side.project(project), -offset) };
            let (own, other) = if i == 0 { (&app.grid, &shadow.grid) } else { (&shadow.grid, &app.grid) };
            let key = (RefKey::current(reference, of, &own.image, &other.image, shift), of.versions().original_version_id.clone());
            if shadow.refs[i].as_ref() == Some(&key) {
                continue;
            }
            let (baseline, enabled, trouble) = measured_against(reference, of, own, &other.image, shift, ["A", "B"][i]);
            problem = trouble.or(problem);
            let grid = if i == 0 { &mut app.grid } else { &mut shadow.grid };
            if let Some(original) = of.original(grid.element_index).filter(|b| b.len() == grid.image.len()) {
                grid.set_sources(original, baseline, enabled);
            } else {
                let previous = grid.image.original().to_vec();
                grid.show_original_baseline(&previous);
                problem = Some(format!("Side {}'s Original is unavailable. Comparison disabled.", ["A", "B"][i]));
            }
            // Changing the reference also invalidates difference caches. Record
            // the resulting revisions after both sides have finished updating.
            changed = true;
        }
        if changed {
            shadow.refs = [
                Some((
                    RefKey::current(&app.compare.a_reference, project, &app.grid.image, &shadow.grid.image, offset),
                    project.versions().original_version_id.clone(),
                )),
                Some((
                    RefKey::current(&side.reference, side.project(project), &shadow.grid.image, &app.grid.image, -offset),
                    side.project(project).versions().original_version_id.clone(),
                )),
            ];
        }
        if let (Some(problem), Some(link)) = (problem, self.link.as_mut()) {
            link.note = Some(problem);
        }
        true
    }
}

impl Windows {
    /// Two open windows compared with each other: each is measured against
    /// the reference chosen for it in the compare window. Until one is chosen
    /// a window keeps measuring against its Original, as it does on its own.
    pub(super) fn sync_live_references(&mut self) {
        let Some(link) = self.link.as_ref() else { return };
        let windows = link.windows;
        if windows.contains(&SHADOW) {
            return;
        }
        let shifts = [link.shift(0), link.shift(1)];
        let mut problem = None;
        for i in 0..2 {
            let update = {
                let app = |id: u64| if id == 0 { Some(&self.first) } else { self.others.iter().find(|o| o.id == id).map(|o| &o.app) };
                let (Some(own), Some(other)) = (app(windows[i]), app(windows[1 - i])) else { return };
                let Some(project) = own.session_project(&self.projects) else { continue };
                let reference = &own.compare.a_reference;
                let key = (
                    RefKey::current(reference, project, &own.grid.image, &other.grid.image, shifts[i]),
                    project.versions().original_version_id.clone(),
                );
                if self.live_refs[i].as_ref() == Some(&key) {
                    continue;
                }
                let untouched = self.live_refs[i].is_none() && *reference == Reference::Original;
                let original = project.original(own.grid.element_index).filter(|b| b.len() == own.grid.image.len()).map(<[u8]>::to_vec);
                let measured = (!untouched && *reference != Reference::Original)
                    .then(|| measured_against(reference, project, &own.grid, &other.grid.image, shifts[i], ["A", "B"][i]));
                (key, untouched, original, measured)
            };
            let (key, untouched, original, measured) = update;
            self.live_refs[i] = Some(key);
            if untouched {
                continue;
            }
            let Some(app) = self.app(windows[i]) else { return };
            match (original, measured) {
                (Some(original), Some((baseline, enabled, trouble))) => {
                    app.grid.set_sources(&original, baseline, enabled);
                    problem = trouble.or(problem);
                }
                (Some(original), None) => app.grid.show_original_baseline(&original),
                (None, _) => problem = Some(format!("Side {}'s Original is unavailable, so its reference stays as it was.", ["A", "B"][i])),
            }
        }
        if let (Some(problem), Some(link)) = (problem, self.link.as_mut()) {
            link.note = Some(problem);
        }
    }
}
