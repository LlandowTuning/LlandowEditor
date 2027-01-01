//! Rebase the selected element and every version's optional file layout.

use std::collections::BTreeMap;

use super::{Error, Target};
use crate::formats::Layout;
use crate::project::{Backing, Manifest, Region, Version};

impl Target<'_> {
    pub(super) fn layouts(&self, versions: &[Version]) -> Result<BTreeMap<String, Layout>, Error> {
        let mut layouts = BTreeMap::new();
        for v in versions {
            if let Some(layout) = &v.elements[self.id].layout {
                let placed =
                    layout.placed(self.geo.front(), self.geo.new_len).map_err(|e| Error::VersionRefused(format!("{}: {e}", v.name)))?;
                layouts.insert(v.version_id.clone(), placed);
            }
        }
        Ok(layouts)
    }

    pub(super) fn manifest(&self, mut manifest: Manifest) -> Result<Manifest, Error> {
        let element = &mut manifest.elements[self.index];
        element.length = self.geo.new_len;
        element.regions.retain_mut(|region| self.move_region(region));
        manifest
            .validate()
            .map_err(|reason| Error::VersionRefused(format!("after the resize the project layout would not be valid: {reason}")))?;
        Ok(manifest)
    }

    /// A whole-image region grows with its image. Other image regions keep
    /// the logical addresses of the bytes that survive, including after a cut.
    fn move_region(&self, region: &mut Region) -> bool {
        let Backing::Image { offset, .. } = &mut region.backing else { return true };
        if *offset == 0 && region.length == self.geo.old_len {
            region.length = self.geo.new_len;
            return true;
        }
        let Some(end) = offset.checked_add(region.length) else { return false };
        let Some(kept) = self.geo.clipped(*offset, end) else { return false };
        region.start += self.geo.kept().start.saturating_sub(*offset);
        region.length = kept.end - kept.start;
        *offset = kept.start;
        true
    }
}
