//! Give a breakpoint's slot to a new one. The size of a map in the file is
//! fixed, so dropping a row or column that adds little frees its slot for a
//! breakpoint somewhere more useful. The values follow by resampling.
use super::resample::sample;
use super::*;

/// A replaced breakpoint, worked out before it is applied.
#[derive(Clone, Debug)]
pub struct ReplacedBreakpoint {
    /// The new axis and every value, ready for one undo step.
    pub resampled: Resampled,
    /// The new breakpoint as the axis stores it.
    pub value: f64,
    /// The old surface against the new one, as stored, over every cell at the
    /// old breakpoints, in the map's unit.
    pub maximum: f64,
    pub mean: f64,
}

/// Drop interior breakpoint `index` of an axis, put one in at `value` and
/// resample the whole map. Refused when `value` is a breakpoint already, or
/// becomes one or falls out of order once stored.
pub fn replace_breakpoint(map: &MapDef, image: &Image, dir: AxisDir, index: usize, value: f64) -> Result<ReplacedBreakpoint, String> {
    let old = map.axis_values(dir, image);
    if !value.is_finite() {
        return Err("Enter a finite breakpoint.".into());
    }
    if index == 0 || index + 1 >= old.len() {
        return Err("Choose an interior breakpoint.".into());
    }
    if old.contains(&value) {
        return Err(format!("{value} is a breakpoint already. Choose a value between two breakpoints."));
    }
    let mut axis = old.clone();
    axis.remove(index);
    let falling = old[0] > old[old.len() - 1];
    let at = axis.iter().position(|&x| if falling { x < value } else { x > value }).unwrap_or(axis.len());
    axis.insert(at, value);
    let resampled = match dir {
        AxisDir::X => resample(map, image, Some(&axis), None),
        AxisDir::Y => resample(map, image, None, Some(&axis)),
    }?;
    let stored = match dir {
        AxisDir::X => &resampled.x,
        AxisDir::Y => &resampled.y,
    };
    if *stored == old {
        return Err(format!("{value} is stored as {}, the breakpoint it would replace.", old[index]));
    }
    let value = stored[at];

    let mut values = resampled.values.clone();
    for v in values.iter_mut().flatten() {
        *v = map.value_of(map.try_raw_for(*v)?.0);
    }
    let along = |d| (d == dir).then_some(old.as_slice());
    let (again, _) = sample(&resampled.x, &resampled.y, &values, along(AxisDir::X), along(AxisDir::Y));
    let (mut maximum, mut mean, mut count) = (0.0_f64, 0.0, 0.0);
    for (r, row) in again.iter().enumerate() {
        for (c, new) in row.iter().enumerate() {
            let now = map.value_at(image, r, c).ok_or_else(|| format!("the cell in row {}, column {} is not a number", r + 1, c + 1))?;
            let error = (new - now).abs();
            if !error.is_finite() {
                return Err("The reconstruction exceeds the numeric range.".into());
            }
            maximum = maximum.max(error);
            count += 1.0;
            mean += (error - mean) / count;
        }
    }
    Ok(ReplacedBreakpoint { resampled, value, maximum, mean })
}

/// Where a replacement goes unless the user says otherwise: the middle, as
/// stored, of the widest gap left once `index` is dropped. On an even axis
/// that middle is the dropped breakpoint itself, so a gap whose middle cannot
/// be used gives way to the next widest.
pub fn default_breakpoint(map: &MapDef, image: &Image, dir: AxisDir, index: usize) -> Option<f64> {
    let mut axis = map.axis_values(dir, image);
    if index == 0 || index + 1 >= axis.len() {
        return None;
    }
    axis.remove(index);
    let mut gaps: Vec<(f64, f64)> = axis.windows(2).map(|w| ((w[1] - w[0]).abs(), w[0] + (w[1] - w[0]) / 2.0)).collect();
    // A stable sort, so equal gaps are tried in axis order.
    gaps.sort_by(|a, b| b.0.total_cmp(&a.0));
    gaps.into_iter().find_map(|(_, middle)| replace_breakpoint(map, image, dir, index, middle).ok()).map(|r| r.value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::History;

    fn memory(address: u64) -> AxisSource {
        AxisSource::Memory { address, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None }
    }

    /// 5 columns by 2 rows at 8, X at 0, Y at 5.
    fn example(x: [u8; 5], values: [u8; 10]) -> (MapDef, Image) {
        let mut map = MapDef::new("Table", "e", 8, 5, 2, DataMode::U8);
        map.x_axis.source = memory(0);
        map.y_axis.source = memory(5);
        let mut bytes = x.to_vec();
        bytes.extend([1, 2, 0]);
        bytes.extend(values);
        (map, Image::new(bytes))
    }

    #[test]
    fn a_redundant_column_moves_to_the_widest_gap_without_error_as_one_step() {
        // Column 2 lies on the line between its neighbours.
        let (map, mut image) = example([0, 10, 20, 30, 100], [0, 10, 20, 50, 120, 5, 5, 5, 15, 85]);
        let before = image.data().to_vec();
        assert_eq!(default_breakpoint(&map, &image, AxisDir::X, 1), Some(65.));
        let r = replace_breakpoint(&map, &image, AxisDir::X, 1, 65.).unwrap();
        assert_eq!(r.resampled.x, [0., 20., 30., 65., 100.]);
        assert_eq!(r.value, 65.);
        assert!(r.maximum < 1e-9 && r.mean < 1e-9);
        let mut history = History::default();
        let step = r.resampled.proposal(&map, &image).unwrap();
        history.apply(&mut image, step);
        assert_eq!(image.data()[..5], [0, 20, 30, 65, 100]);
        assert_eq!(image.data()[8..], [0, 20, 50, 85, 120, 5, 5, 15, 50, 85]);
        assert_eq!(history.len(), 1);
        history.undo(&mut image).unwrap();
        assert_eq!(image.data(), before);
    }

    #[test]
    fn the_error_is_measured_at_the_old_breakpoints() {
        // Without column 2 the first row reads 10 there instead of 40.
        let (map, image) = example([0, 10, 20, 30, 100], [0, 40, 20, 30, 100, 0, 0, 0, 0, 0]);
        let r = replace_breakpoint(&map, &image, AxisDir::X, 1, 50.).unwrap();
        assert!((r.maximum - 30.).abs() < 1e-9);
        assert!((r.mean - 3.).abs() < 1e-9, "over all ten cells");
    }

    #[test]
    fn rows_and_falling_axes_keep_their_order() {
        let (map, image) = example([100, 30, 20, 10, 0], [120, 50, 20, 10, 0, 85, 15, 5, 5, 5]);
        assert_eq!(default_breakpoint(&map, &image, AxisDir::X, 3), Some(65.));
        let r = replace_breakpoint(&map, &image, AxisDir::X, 3, 65.).unwrap();
        assert_eq!(r.resampled.x, [100., 65., 30., 20., 0.]);
        assert!(r.maximum < 1e-9);

        let mut tall = MapDef::new("Column", "e", 4, 1, 4, DataMode::U8);
        tall.y_axis.source = memory(0);
        let image = Image::new(vec![0, 10, 20, 60, 0, 10, 20, 100]);
        let r = replace_breakpoint(&tall, &image, AxisDir::Y, 1, 40.).unwrap();
        assert_eq!(r.resampled.y, [0., 20., 40., 60.]);
        assert_eq!(r.resampled.values, [[0.], [20.], [60.], [100.]]);
    }

    #[test]
    fn an_even_axis_does_not_offer_the_dropped_breakpoint_back() {
        let (map, image) = example([0, 10, 20, 30, 40], [0; 10]);
        assert_eq!(default_breakpoint(&map, &image, AxisDir::X, 1), Some(25.));
        // No whole number is left between these.
        let (map, image) = example([1, 2, 3, 4, 5], [0; 10]);
        assert_eq!(default_breakpoint(&map, &image, AxisDir::X, 2), None);
        assert_eq!(default_breakpoint(&map, &image, AxisDir::X, 0), None);
        assert_eq!(default_breakpoint(&map, &image, AxisDir::Y, 1), None, "two rows have no interior");
    }

    #[test]
    fn a_value_that_repeats_or_reorders_breakpoints_is_refused() {
        let (map, image) = example([0, 10, 20, 30, 100], [0; 10]);
        let refuse = |index, value| replace_breakpoint(&map, &image, AxisDir::X, index, value).err().unwrap();
        assert!(refuse(1, 30.).contains("already"));
        assert!(refuse(1, 10.).contains("already"));
        assert!(refuse(1, 10.2).contains("would replace"));
        assert!(refuse(1, 30.2).contains("rise or fall"), "stored on top of its neighbour");
        assert!(refuse(1, 300.).contains("does not fit"));
        assert!(refuse(1, f64::NAN).contains("finite"));
        assert!(refuse(0, 50.).contains("interior") && refuse(4, 50.).contains("interior"));
        let (mut fixed, image) = example([0, 10, 20, 30, 100], [0; 10]);
        fixed.x_axis.source = AxisSource::Fixed { values: vec![0., 10., 20., 30., 100.] };
        assert!(replace_breakpoint(&fixed, &image, AxisDir::X, 1, 50.).is_err());
        let (map, image) = example([0, 20, 10, 30, 100], [0; 10]);
        assert!(replace_breakpoint(&map, &image, AxisDir::X, 1, 50.).is_err(), "nothing to resample from");
    }
}
