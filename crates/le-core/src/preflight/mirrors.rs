//! Mirror declarations are tied to stable memory IDs and local byte offsets.
//! Comparison never writes. The supplied active bytes can be an unsaved edit
//! or a corrected export candidate differing from both disk and the grid.
use super::{Finding, Review};
use crate::project::{Project, fsio};
use serde::{Deserialize, Serialize};
use std::ops::Range;

pub const FILE: &str = "mirror-ranges.json";
const LIMIT: u64 = 1 << 20;
const MAX_MIRROR: usize = 16 << 20;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct End {
    pub element: String,
    pub offset: usize,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub name: String,
    pub from: End,
    pub to: End,
    pub length: usize,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Rules {
    pub schema_version: u32,
    pub rules: Vec<Rule>,
}

impl Rules {
    pub fn read(p: &Project) -> Result<Self, String> {
        let bytes = match fsio::read_confined(p.root(), &p.root().join(FILE), LIMIT) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self { schema_version: 1, rules: Vec::new() }),
            Err(e) => return Err(e.to_string()),
        };
        let file: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if file.schema_version != 1 {
            return Err("Unsupported mirror range file version.".into());
        }
        Ok(file)
    }

    pub fn save(&self, p: &Project, prior: &Self) -> Result<(), String> {
        if !p.is_writable() {
            return Err("Read-only project.".into());
        }
        if Self::read(p)? != *prior {
            return Err("Mirror list changed. Reload the list.".into());
        }
        fsio::atomic_write(&p.root().join(FILE), &self.encode()?).map_err(|e| e.to_string())
    }

    /// The file's bytes, never more than [`Rules::read`] accepts.
    pub(crate) fn encode(&self) -> Result<Vec<u8>, String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("The mirror list exceeds 1 MiB.".into());
        }
        Ok(bytes)
    }
}

impl End {
    pub fn resolve(&self, p: &Project, n: usize) -> Result<(usize, Range<usize>), String> {
        let i = p.manifest().elements.iter().position(|e| e.element_id == self.element).ok_or("Memory no longer present.")?;
        let end = self.offset.checked_add(n).filter(|&v| v <= p.working(i).map_or(0, <[u8]>::len)).ok_or("Range exceeds its memory.")?;
        Ok((i, self.offset..end))
    }
}

impl Rule {
    pub fn ranges(&self, p: &Project) -> Result<[(usize, Range<usize>); 2], String> {
        if self.length == 0 || self.length > MAX_MIRROR {
            return Err("Use a length from 1 byte to 16 MiB.".into());
        }
        let (a, ra) = self.from.resolve(p, self.length)?;
        let (b, rb) = self.to.resolve(p, self.length)?;
        if a == b && ra.start < rb.end && rb.start < ra.end {
            return Err("Overlapping mirror ranges are not allowed.".into());
        }
        Ok([(a, ra), (b, rb)])
    }

    fn difference<'a>(
        &self,
        p: &Project,
        active: usize,
        memory: &impl Fn(usize) -> Option<&'a [u8]>,
    ) -> Result<Option<(Option<usize>, String)>, String> {
        let [(a, ra), (b, rb)] = self.ranges(p)?;
        let left = memory(a).and_then(|v| v.get(ra.clone())).ok_or("Missing source memory.")?;
        let right = memory(b).and_then(|v| v.get(rb.clone())).ok_or("Missing destination memory.")?;
        Ok(left.iter().zip(right).position(|(x, y)| x != y).map(|i| {
            let at = if a == active {
                Some(ra.start + i)
            } else if b == active {
                Some(rb.start + i)
            } else {
                None
            };
            (
                at,
                format!(
                    "{} · {} + {:X}h = {:02X}, {} + {:X}h = {:02X}",
                    self.name,
                    self.from.element,
                    ra.start + i,
                    left[i],
                    self.to.element,
                    rb.start + i,
                    right[i]
                ),
            )
        }))
    }
}

pub fn check(p: &Project, bytes: &[u8]) -> Review {
    let active = p.active_index();
    check_images(p, active, &|i| if i == active { Some(bytes) } else { p.working(i) }, Rules::read(p).as_ref())
}

pub(super) fn check_images<'a>(
    p: &Project,
    active: usize,
    memory: &impl Fn(usize) -> Option<&'a [u8]>,
    rules: Result<&Rules, &String>,
) -> Review {
    let mut report = Review::default();
    match rules {
        Err(e) => report.note(Finding::MirrorUnchecked, None, || format!("Cannot read mirror pairs. {e}")),
        Ok(file) => {
            // Bound the work even if an external file repeats large ranges.
            let mut budget = 128usize << 20;
            for (i, rule) in file.rules.iter().enumerate() {
                let Some(left) = budget.checked_sub(rule.length.min(MAX_MIRROR)) else {
                    report.note(Finding::MirrorUnchecked, None, || {
                        format!("{} pairs exceed the automatic scan limit. Check the pairs individually.", file.rules.len() - i)
                    });
                    break;
                };
                budget = left;
                match rule.difference(p, active, memory) {
                    Ok(Some((at, detail))) => report.note(Finding::MirrorDivergence, at, || detail),
                    Err(e) => report.note(Finding::MirrorUnchecked, None, || format!("{} · {e}", rule.name)),
                    Ok(None) => {}
                }
            }
        }
    }
    report
}
