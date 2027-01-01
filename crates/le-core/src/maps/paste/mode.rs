//! How pasted values meet the values already there (paste special). The map
//! window and the hex grid share this arithmetic, in shown units. Placing,
//! rounding and clipping stay with each paste.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The pasted value.
    #[default]
    Replace,
    /// Current + pasted.
    Add,
    /// Current changed by pasted percent.
    Percent,
    /// Original + pasted, so a second paste does not add twice.
    AddToOriginal,
    /// The pasted value where it is above the current one.
    OnlyHigher,
    /// The pasted value where it is below the current one.
    OnlyLower,
}

impl Mode {
    pub const ALL: [Mode; 6] = [Mode::Replace, Mode::Add, Mode::Percent, Mode::AddToOriginal, Mode::OnlyHigher, Mode::OnlyLower];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Replace => "Replace",
            Mode::Add => "Add",
            Mode::Percent => "Percent",
            Mode::AddToOriginal => "Add to Original",
            Mode::OnlyHigher => "Only where higher",
            Mode::OnlyLower => "Only where lower",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Mode::Replace => "Each cell takes the pasted value.",
            Mode::Add => "Each cell becomes its current value plus the pasted value.",
            Mode::Percent => "Each cell changes by the pasted percentage. 5 raises it by 5 %.",
            Mode::AddToOriginal => "Each cell becomes the Original's value plus the pasted value. Pasting twice does not add twice.",
            Mode::OnlyHigher => "Only cells where the pasted value is above the current value change.",
            Mode::OnlyLower => "Only cells where the pasted value is below the current value change.",
        }
    }

    /// What the undo step is called.
    pub fn step_label(self) -> &'static str {
        match self {
            Mode::Replace => "paste values",
            Mode::Add => "paste, adding",
            Mode::Percent => "paste as percent",
            Mode::AddToOriginal => "paste, adding to Original",
            Mode::OnlyHigher => "paste where higher",
            Mode::OnlyLower => "paste where lower",
        }
    }

    /// The value to store, before rounding, or `None` to leave the cell alone.
    pub fn result(self, pasted: f64, current: f64, original: f64) -> Option<f64> {
        match self {
            Mode::Replace => Some(pasted),
            Mode::Add => Some(current + pasted),
            Mode::Percent => Some(current * (1.0 + pasted / 100.0)),
            Mode::AddToOriginal => Some(original + pasted),
            Mode::OnlyHigher => (pasted > current).then_some(pasted),
            Mode::OnlyLower => (pasted < current).then_some(pasted),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::Mode;
    use crate::edit::History;

    const BLOCK: Corners = Corners::new(CellPos::new(0, 0), CellPos::new(0, 3));

    /// Four cells whose Original is 100, 100, 100, 100 and now 100, 120, 80, 250.
    fn example() -> (MapDef, Image) {
        let mut map = MapDef::new("Curve", "e", 4, 4, 1, DataMode::U8);
        map.unit = "ratio".into();
        map.x_axis.source = AxisSource::Memory { address: 0, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
        let mut image = Image::new(vec![1, 2, 3, 4, 100, 100, 100, 100]);
        image.write(5, &[120, 80, 250]);
        (map, image)
    }

    #[test]
    fn each_mode_works_out_its_own_result() {
        for (mode, expected) in [
            (Mode::Replace, Some(10.)),
            (Mode::Add, Some(60.)),
            (Mode::Percent, Some(55.)),
            (Mode::AddToOriginal, Some(50.)),
            (Mode::OnlyHigher, None),
            (Mode::OnlyLower, Some(10.)),
        ] {
            let got = mode.result(10., 50., 40.);
            assert!(got == expected || got.zip(expected).is_some_and(|(a, b)| (a - b).abs() < 1e-9), "{mode:?}: {got:?}");
        }
        assert_eq!(Mode::OnlyHigher.result(50., 50., 0.), None, "an equal value is not higher");
        assert_eq!(Mode::OnlyLower.result(50., 50., 0.), None);
    }

    #[test]
    fn a_plain_block_is_previewed_and_applied_as_one_step_in_every_mode() {
        for (mode, text, expected) in [
            (Mode::Replace, "1 2 3 4", [1, 2, 3, 4]),
            (Mode::Add, "-5 5 0 5", [95, 125, 80, 255]),
            (Mode::Percent, "10 -10 0 1.2", [110, 108, 80, 253]),
            (Mode::AddToOriginal, "1 2 3 -4", [101, 102, 103, 96]),
            (Mode::OnlyHigher, "110 110 110 110", [110, 120, 110, 250]),
            (Mode::OnlyLower, "110 110 110 110", [100, 110, 80, 110]),
        ] {
            let (map, mut image) = example();
            let before = image.data().to_vec();
            let p = prepare_special(&map, &image, BLOCK, text, mode).unwrap();
            assert_eq!(image.data(), before, "a preview writes nothing");
            for cell in &p.values {
                assert_eq!(cell.stored, f64::from(expected[cell.col]), "{mode:?}");
            }
            let mut history = History::default();
            history.apply(&mut image, p.proposal(true).unwrap());
            assert_eq!(image.data()[4..], expected, "{mode:?}");
            assert_eq!(history.len(), 1);
            history.undo(&mut image).unwrap();
            assert_eq!(image.data(), before);
        }
    }

    #[test]
    fn adding_to_the_original_twice_does_not_stack() {
        let (map, mut image) = example();
        let paste = |image: &Image| prepare_special(&map, image, BLOCK, "5 5 5 5", Mode::AddToOriginal).unwrap().values_only;
        let mut history = History::default();
        let first = paste(&image);
        history.apply(&mut image, first);
        assert_eq!(image.data()[4..], [105; 4]);
        assert!(paste(&image).is_empty());
        // A comparison reference does not take the Original's place.
        let original = image.original().to_vec();
        assert!(image.set_sources(&original, vec![50; 8], true));
        assert!(paste(&image).is_empty());
    }

    #[test]
    fn only_replace_offers_the_axes_and_masks_hold_in_every_mode() {
        let (map, image) = example();
        let text = "\t1\t2\t3\t9\n0\t1\tX\t1\t1";
        let at = Corners::new(CellPos::new(0, 0), CellPos::new(0, 0));
        assert!(!prepare_special(&map, &image, at, text, Mode::Replace).unwrap().changed_axis_offsets().is_empty());
        for mode in Mode::ALL.into_iter().skip(1) {
            let p = prepare_special(&map, &image, at, text, mode).unwrap();
            assert_eq!(p.masked, 1);
            assert!(p.values.iter().all(|c| c.col != 1));
            assert!(p.changed_axis_offsets().is_empty());
            assert!(p.proposal(true).unwrap().patches.iter().all(|p| p.offset >= 4), "{mode:?} leaves the axis alone");
        }
    }

    #[test]
    fn only_a_replacing_paste_repairs_a_cell_that_shows_no_number() {
        // A float of all ones is not a number, as in erased flash.
        let map = MapDef::new("Floats", "e", 0, 2, 1, DataMode::F32HiLo);
        let mut bytes = vec![0xFF; 4];
        bytes.extend(2.0f32.to_be_bytes());
        let mut image = Image::new(bytes);
        let both = Corners::new(CellPos::new(0, 0), CellPos::new(0, 1));
        let p = prepare_special(&map, &image, both, "1.5 3", Mode::Replace).unwrap();
        assert!(p.values[0].old.is_nan() && p.values[0].stored == 1.5);
        assert_eq!((p.values[1].old, p.values[1].stored), (2.0, 3.0));
        History::default().apply(&mut image, p.proposal(true).unwrap());
        assert_eq!(image.data()[..4], 1.5f32.to_be_bytes());
        // Every other mode needs the value that is there.
        let image = Image::new(vec![0xFF; 8]);
        for mode in Mode::ALL.into_iter().skip(1) {
            let refused = prepare_special(&map, &image, both, "1 1", mode).err().unwrap();
            // A percentage is refused sooner, for want of a ratio scale.
            assert!(refused.contains("cannot be read") || mode == Mode::Percent, "{mode:?}: {refused}");
        }
    }

    #[test]
    fn modes_work_in_shown_values_on_a_signed_scaled_map() {
        // Stored -100, 50 and 200 show as -10, 5 and 20.
        let mut map = MapDef::new("Trim", "e", 0, 3, 1, DataMode::U16HiLo);
        (map.signed, map.factor, map.unit) = (true, 0.1, "ratio".into());
        let stored = |image: &Image| [0, 2, 4].map(|at| i16::from_be_bytes([image.data()[at], image.data()[at + 1]]));
        let block = Corners::new(CellPos::new(0, 0), CellPos::new(0, 2));
        for (mode, text, expected) in [
            (Mode::Add, "2.5 -5 0", [-75, 0, 200]),
            (Mode::AddToOriginal, "-1 -1 -1", [-110, 40, 190]),
            (Mode::OnlyHigher, "0 0 0", [0, 50, 200]),
            (Mode::OnlyLower, "0 0 0", [-100, 0, 0]),
        ] {
            let mut bytes = Vec::new();
            for v in [-100i16, 50, 200] {
                bytes.extend(v.to_be_bytes());
            }
            let mut image = Image::new(bytes);
            let p = prepare_special(&map, &image, block, text, mode).unwrap();
            History::default().apply(&mut image, p.proposal(true).unwrap());
            assert_eq!(stored(&image), expected, "{mode:?}");
        }
        // A percentage of a value that can be negative has no plain meaning.
        let image = Image::new(vec![0; 6]);
        assert!(prepare_special(&map, &image, block, "1 1 1", Mode::Percent).err().unwrap().contains("ratio scale"));
    }

    #[test]
    fn clipping_is_counted_and_unsuitable_input_is_refused() {
        let (mut map, image) = example();
        let p = prepare_special(&map, &image, BLOCK, "10 10 10 10", Mode::Add).unwrap();
        assert_eq!((p.values_only.clamped, p.values[3].stored), (1, 255.));
        let none = prepare_special(&map, &image, BLOCK, "0 0 0 0", Mode::OnlyHigher).unwrap();
        assert!(none.values.is_empty() && none.values_only.is_empty() && none.masked == 0);
        for text in ["", "1 2", "1 2 3 a", "1 2 3 4 5", "1 2 3 4\n1 2 3 4"] {
            assert!(prepare_special(&map, &image, BLOCK, text, Mode::Add).is_err(), "{text:?}");
        }
        map.unit = "°C".into();
        assert!(prepare_special(&map, &image, BLOCK, "1 1 1 1", Mode::Percent).err().unwrap().contains("ratio"));
        map.unit = "ratio".into();
        map.bounds.max = Some(200.);
        assert!(prepare_special(&map, &image, BLOCK, "150 0 0 0", Mode::Add).err().unwrap().contains("bounds"));
    }
}
