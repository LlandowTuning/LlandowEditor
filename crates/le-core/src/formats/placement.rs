//! Mapping a text file to a project element, and back to an export.
use super::{FileFormat, FormatError, FormatInfo, HexStart, Layout};

impl Layout {
    /// Original absolute execution address, independent of the data base.
    pub fn entry_point(&self) -> Option<u32> {
        match &self.info {
            FormatInfo::Binary => None,
            FormatInfo::IntelHex(h) => h.start.map(|start| match start {
                HexStart::Linear(address) => address,
                HexStart::Segment { cs, ip } => (u32::from(cs) << 4) + u32::from(ip),
            }),
            FormatInfo::SRecord(s) => s.start,
        }
    }

    /// Place this file at a signed offset in an element of the given size.
    /// Kept bytes retain their ECU addresses. New padding is occupied data.
    /// A flat image cannot represent a leading or trailing hole.
    pub fn placed(&self, offset: i64, len: u64) -> Result<Self, FormatError> {
        self.check_len(self.span())?;
        let base = i128::from(self.base_address) - i128::from(offset);
        if base < 0 || len == 0 || len > u32::MAX as u64 || base + i128::from(len) > 1 << 32 {
            return Err(FormatError::new(0, "this placement would take the file outside the 32-bit address space"));
        }
        let base = base as u64;
        let end = base + len;
        let mut result = self.clone();
        result.blocks.retain_mut(|block| {
            let start = u64::from(block.start).max(base);
            let stop = block.end().min(end);
            if start >= stop {
                return false;
            }
            block.start = start as u32;
            block.len = (stop - start) as u32;
            true
        });
        if result.blocks.is_empty() {
            return Err(FormatError::new(0, "the placement keeps no data records"));
        }
        result.base_address = base as u32;
        if base < u64::from(self.base_address) {
            result.blocks[0].len += self.base_address - result.base_address;
            result.blocks[0].start = result.base_address;
        }
        let last = result.blocks.last_mut().unwrap();
        if end > u64::from(self.base_address) + self.span() {
            last.len = (end - u64::from(last.start)) as u32;
        }
        if result.blocks[0].start != result.base_address || result.span() != len {
            return Err(FormatError::new(0, "choose a placement that does not cut through a gap between records"));
        }
        Ok(result)
    }

    /// Omitted bytes must still be the original gap fill, including after
    /// corrections made immediately before writing the file.
    pub fn changed_gap(&self, bytes: &[u8]) -> Result<bool, FormatError> {
        self.check(bytes)?;
        let base = u64::from(self.base_address);
        Ok(self.blocks.windows(2).any(|pair| {
            let start = (pair[0].end() - base) as usize;
            let end = (u64::from(pair[1].start) - base) as usize;
            bytes[start..end].iter().any(|&b| b != self.fill)
        }))
    }

    /// Write the selected data base without relocating the execution address.
    /// Conversions retain a linear entry point when the source supplies one.
    pub fn for_export(&self, bytes: &[u8], format: FileFormat, base: u32, include_gaps: bool) -> Result<Self, FormatError> {
        if u64::from(base) + bytes.len() as u64 > 1 << 32 || bytes.len() > u32::MAX as usize {
            return Err(FormatError::new(0, "export would exceed the 32-bit address space"));
        }
        if format == FileFormat::Binary {
            return Ok(Self::new(format, base, bytes.len() as u32));
        }
        self.check(bytes)?;
        let mut layout = self.clone();
        if include_gaps {
            layout.make_dense();
        } else if self.changed_gap(bytes)? {
            return Err(FormatError::new(0, "a gap contains edits. Select Include gaps to write every byte"));
        }
        if format != self.format() {
            layout.info = Self::new(format, base, 0).info;
            match &mut layout.info {
                FormatInfo::IntelHex(h) => h.start = self.entry_point().map(HexStart::Linear),
                FormatInfo::SRecord(s) => s.start = self.entry_point(),
                FormatInfo::Binary => unreachable!(),
            }
        }
        for block in &mut layout.blocks {
            block.start = base + (block.start - self.base_address);
        }
        layout.base_address = base;
        Ok(layout)
    }
}
