//! The two figures the map finder is judged by, counted on made-up images
//! whose maps are known (`synth`):
//!
//! - **maps found**: of the planted maps, the share proposed exactly;
//! - **false proposals**: every other proposal, per 8 MiB of image and as a
//!   share of all proposals.
//!
//! A proposal is right when its address, columns, rows, cell kind, stored
//! order and both axis addresses equal one planted map. Anything else is
//! false, the right place with the wrong shape included. A planted map counts
//! once: a second proposal of the same map is false.
//!
//! Standard library and `synth` only (as a sibling module), so a test of
//! another crate can include both files with `#[path]`.

use std::collections::BTreeMap;
use std::fmt;

use super::synth::{Cells, Layout, Noise, Truth};

/// What a finder proposed, reduced to what makes it right or false.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proposal {
    /// Where the values start.
    pub address: u64,
    pub columns: u32,
    pub rows: u32,
    pub cells: Cells,
    pub column_major: bool,
    pub x_axis: Option<u64>,
    pub y_axis: Option<u64>,
}

impl Proposal {
    /// The proposal that is right for `truth`.
    pub fn exact(truth: &Truth) -> Proposal {
        Proposal {
            address: truth.values,
            columns: truth.columns,
            rows: truth.rows,
            cells: truth.cells,
            column_major: truth.column_major,
            x_axis: Some(truth.x_axis),
            y_axis: truth.y_axis,
        }
    }

    fn is(&self, truth: &Truth) -> bool {
        // One row or one column reads the same in either order.
        let one_line = truth.rows == 1 || truth.columns == 1;
        self.address == truth.values
            && self.columns == truth.columns
            && self.rows == truth.rows
            && self.cells == truth.cells
            && (one_line || self.column_major == truth.column_major)
            && self.x_axis == Some(truth.x_axis)
            && self.y_axis == truth.y_axis
    }
}

/// For every proposal, in the order given, the planted map it is right for
/// (an index into `truths`), or `None` for a false one. A map is taken once.
pub fn matches(truths: &[Truth], proposals: &[Proposal]) -> Vec<Option<usize>> {
    let mut taken = vec![false; truths.len()];
    proposals
        .iter()
        .map(|p| {
            let hit = (0..truths.len()).find(|i| !taken[*i] && p.is(&truths[*i]));
            if let Some(i) = hit {
                taken[i] = true;
            }
            hit
        })
        .collect()
}

/// How large a map is, by its smaller side (a curve: by its length).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Size {
    /// Under 6.
    Small,
    /// 6 to 11.
    Medium,
    /// 12 or more.
    Large,
}

impl Size {
    pub fn of(truth: &Truth) -> Size {
        let side = if truth.rows == 1 { truth.columns } else { truth.columns.min(truth.rows) };
        match side {
            0..6 => Size::Small,
            6..12 => Size::Medium,
            _ => Size::Large,
        }
    }
}

/// The group a planted map is counted in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Class {
    pub layout: Layout,
    pub cells: Cells,
    pub size: Size,
    pub noise: Noise,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub planted: usize,
    pub found: usize,
}

/// The counts behind the two figures, for one image or, after [`Score::add`], for many.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Score {
    /// Planted and found maps, by class.
    pub classes: BTreeMap<Class, Tally>,
    /// Every proposal, right or false.
    pub proposals: usize,
    /// The false ones.
    pub false_proposals: usize,
    /// Bytes of image searched.
    pub bytes: u64,
}

impl Score {
    /// Compare what was proposed for one image with what was planted in it.
    pub fn of(truths: &[Truth], proposals: &[Proposal], image_len: usize) -> Score {
        let mut score = Score { proposals: proposals.len(), bytes: image_len as u64, ..Score::default() };
        let mut found = vec![false; truths.len()];
        for hit in matches(truths, proposals) {
            match hit {
                Some(i) => found[i] = true,
                None => score.false_proposals += 1,
            }
        }
        for (truth, found) in truths.iter().zip(found) {
            let class = Class { layout: truth.layout, cells: truth.cells, size: Size::of(truth), noise: truth.noise };
            let tally = score.classes.entry(class).or_default();
            tally.planted += 1;
            tally.found += usize::from(found);
        }
        score
    }

    /// Add the counts of another image.
    pub fn add(&mut self, other: &Score) {
        for (class, tally) in &other.classes {
            let mine = self.classes.entry(*class).or_default();
            mine.planted += tally.planted;
            mine.found += tally.found;
        }
        self.proposals += other.proposals;
        self.false_proposals += other.false_proposals;
        self.bytes += other.bytes;
    }

    /// Planted and found maps of the classes `pick` accepts.
    pub fn tally(&self, pick: impl Fn(&Class) -> bool) -> Tally {
        let mut sum = Tally::default();
        for (_, tally) in self.classes.iter().filter(|(class, _)| pick(class)) {
            sum.planted += tally.planted;
            sum.found += tally.found;
        }
        sum
    }

    /// Maps found, 0 to 1, among the classes `pick` accepts. `None` when
    /// no such map was planted: a bar on an empty group must not pass by itself.
    pub fn found(&self, pick: impl Fn(&Class) -> bool) -> Option<f64> {
        let tally = self.tally(pick);
        (tally.planted > 0).then(|| tally.found as f64 / tally.planted as f64)
    }

    /// False proposals per 8 MiB of image.
    pub fn false_per_8_mib(&self) -> f64 {
        if self.bytes == 0 { 0.0 } else { self.false_proposals as f64 * (8u64 << 20) as f64 / self.bytes as f64 }
    }

    /// False proposals as a share of all proposals, 0 to 1.
    pub fn false_share(&self) -> f64 {
        if self.proposals == 0 { 0.0 } else { self.false_proposals as f64 / self.proposals as f64 }
    }
}

/// The two figures, then one line for every class that has planted maps.
impl fmt::Display for Score {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let all = self.tally(|_| true);
        match self.found(|_| true) {
            Some(share) => writeln!(f, "Maps found: {} of {} ({:.1}%)", all.found, all.planted, share * 100.0)?,
            None => writeln!(f, "Maps found: none were planted")?,
        }
        writeln!(
            f,
            "False proposals: {} of {} proposals ({:.1}%), {:.2} per 8 MiB",
            self.false_proposals,
            self.proposals,
            self.false_share() * 100.0,
            self.false_per_8_mib()
        )?;
        for (class, tally) in &self.classes {
            writeln!(
                f,
                "  {:?}, {:?}, {:?}, noise {:?}: {} of {}",
                class.layout, class.cells, class.size, class.noise, tally.found, tally.planted
            )?;
        }
        Ok(())
    }
}
