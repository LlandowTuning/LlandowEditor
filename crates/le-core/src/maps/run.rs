//! A run of maps: copies of one map's layout at regular distances, named by a
//! pattern with a rising number ("Create several maps…").

use super::{MapDef, new_id, next_name};

/// What stands for the number in a name pattern.
pub const NUMBER: &str = "{n}";
/// The most maps one run makes.
pub const MAX_RUN: usize = 500;

/// The copies to make of a map.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// How many new maps; the map they are copied from is not counted.
    pub count: usize,
    /// Bytes from the start of one map to the start of the next.
    pub spacing: u64,
    /// The name of each, with [`NUMBER`] where its number goes.
    pub pattern: String,
    /// The first new map's number as typed: "08" gives 08, 09, 10.
    pub start: String,
    pub folder: String,
}

impl Run {
    /// One copy at the next address after the map, named on from it: "Trim 1"
    /// gives "Trim {n}" from 2, "Boost" gives "Boost {n}" from 2.
    pub fn after(map: &MapDef) -> Run {
        // A map named after its address ("Map at 4A20") is numbered instead.
        let address = format!(" at {:X}", map.address);
        let name = map.name.strip_suffix(&address).map_or_else(|| map.name.clone(), |head| format!("{head} 1"));
        let next = next_name(&name);
        let digits = next.chars().rev().take_while(char::is_ascii_digit).count();
        let (head, start) = next.split_at(next.len() - digits);
        Run {
            count: 1,
            spacing: map.next_address() - map.address,
            pattern: format!("{head}{NUMBER}"),
            start: start.to_string(),
            folder: map.folder.clone(),
        }
    }

    /// The new maps, in address order. They are not yet checked against the
    /// file or other maps. Axes read from memory stay where they are, as in
    /// [`MapDef::next_copy`].
    pub fn build(&self, from: &MapDef) -> Result<Vec<MapDef>, String> {
        if self.count == 0 || self.count > MAX_RUN {
            return Err(format!("make from 1 to {MAX_RUN} maps"));
        }
        if self.spacing == 0 {
            return Err("the spacing must be at least one byte".into());
        }
        if self.pattern.trim().is_empty() {
            return Err("type a name".into());
        }
        if self.count > 1 && !self.pattern.contains(NUMBER) {
            return Err(format!("put {NUMBER} in the name where the number goes"));
        }
        let start = self.start.trim();
        let first = start
            .parse::<u64>()
            .ok()
            .filter(|n| start.bytes().all(|b| b.is_ascii_digit()) && n.checked_add(MAX_RUN as u64).is_some())
            .ok_or("the first number must be a whole number")?;
        let mut symbol = from.symbol.clone();
        let numbered = symbol.ends_with(|c: char| c.is_ascii_digit());
        let mut out = Vec::with_capacity(self.count);
        for i in 0..self.count as u64 {
            let mut m = from.clone();
            m.map_id = new_id();
            m.evidence = None;
            m.address = (i + 1)
                .checked_mul(self.spacing)
                .and_then(|by| from.address.checked_add(by))
                .ok_or("the spacing runs past the end of any file")?;
            m.name = self.pattern.trim().replace(NUMBER, &format!("{:0width$}", first + i, width = start.len()));
            symbol = if numbered { next_name(&symbol) } else { String::new() };
            m.symbol.clone_from(&symbol);
            m.folder = self.folder.trim().to_string();
            out.push(m);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DataMode;

    fn trim() -> MapDef {
        let mut m = MapDef::new("Trim 1", "e", 0x200, 8, 2, DataMode::U16HiLo);
        (m.symbol, m.folder, m.factor) = ("KFTRIM09".into(), "Fuel".into(), 0.5);
        m
    }

    #[test]
    fn the_defaults_continue_from_the_map() {
        let m = trim();
        let run = Run::after(&m);
        assert_eq!((run.count, run.spacing, run.pattern.as_str(), run.start.as_str()), (1, 32, "Trim {n}", "2"));
        let one = run.build(&m).unwrap().remove(0);
        let mut expected = m.next_copy();
        expected.map_id = one.map_id.clone();
        assert_eq!(one, expected, "one map is the same as Copy to next address");
        let named = |name: &str| {
            let r = Run::after(&MapDef::new(name, "e", 0x4A20, 1, 1, DataMode::U8));
            (r.pattern, r.start)
        };
        assert_eq!(named("Boost"), ("Boost {n}".into(), "2".into()));
        assert_eq!(named("KF09"), ("KF{n}".into(), "10".into()));
        assert_eq!(named("Map at 4A20"), ("Map {n}".into(), "2".into()));
    }

    #[test]
    fn addresses_numbers_and_symbols_rise_together() {
        let m = trim();
        let run = Run { count: 3, spacing: 0x40, pattern: "Cyl {n} trim".into(), start: "08".into(), folder: " Fuel/Cylinders ".into() };
        let made = run.build(&m).unwrap();
        let got: Vec<_> = made.iter().map(|m| (m.address, m.name.as_str(), m.symbol.as_str())).collect();
        assert_eq!(got, [(0x240, "Cyl 08 trim", "KFTRIM10"), (0x280, "Cyl 09 trim", "KFTRIM11"), (0x2C0, "Cyl 10 trim", "KFTRIM12")]);
        assert!(made.iter().all(|n| n.folder == "Fuel/Cylinders" && n.factor == 0.5 && n.size_text() == m.size_text()));
        assert!(made.iter().all(|n| n.map_id != m.map_id) && made[0].map_id != made[1].map_id);
    }

    #[test]
    fn a_run_that_cannot_be_made_is_refused() {
        let m = trim();
        let ok = Run { count: 2, ..Run::after(&m) };
        assert!(ok.build(&m).is_ok());
        for (bad, why) in [
            (Run { count: 0, ..ok.clone() }, "from 1 to"),
            (Run { count: MAX_RUN + 1, ..ok.clone() }, "from 1 to"),
            (Run { spacing: 0, ..ok.clone() }, "at least one byte"),
            (Run { spacing: u64::MAX, ..ok.clone() }, "past the end"),
            (Run { pattern: "Trim".into(), ..ok.clone() }, "{n}"),
            (Run { pattern: "  ".into(), ..ok.clone() }, "type a name"),
            (Run { start: "-1".into(), ..ok.clone() }, "whole number"),
            (Run { start: "+1".into(), ..ok.clone() }, "whole number"),
            (Run { start: u64::MAX.to_string(), ..ok.clone() }, "whole number"),
        ] {
            let e = bad.build(&m).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        assert!(Run { pattern: "One".into(), count: 1, ..ok }.build(&m).is_ok(), "one map needs no number");
    }
}
