//! Smoothing with a strength, a direction and fixed edges. The defaults give
//! exactly what [`smooth`] gives.
use super::*;

/// How [`smooth_with`] works on a block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmoothOptions {
    /// How far each cell moves from its current value to the smoothed one, in
    /// percent. Values outside 0 to 100 are held at those ends.
    pub strength: f64,
    /// Take in only the neighbours in the same row, or only those in the same
    /// column. `None` takes both.
    pub along: Option<Along>,
    /// Leave the outer cells of the block as they are. A block one row high
    /// only has edges at its two ends, and likewise a single column.
    pub keep_edges: bool,
}

impl Default for SmoothOptions {
    fn default() -> Self {
        SmoothOptions { strength: 100.0, along: None, keep_edges: false }
    }
}

/// [`smooth`] with options: the same 1-2-1 weights, from the same current
/// values. A cell with no number of its own is only filled at full strength,
/// since there is nothing to blend with.
pub fn smooth_with(map: &MapDef, image: &Image, corners: Corners, options: &SmoothOptions) -> Vec<(usize, f64)> {
    let Edges { top: r0, left: c0, bottom: r1, right: c1 } = corners.edges();
    let (rows, cols) = (map.rows as i64, map.columns as i64);
    let (down, across) = match options.along {
        None => (1, 1),
        Some(Along::Rows) => (0, 1),
        Some(Along::Columns) => (1, 0),
    };
    let share = options.strength.clamp(0.0, 100.0) / 100.0;
    let edge = |i: usize, from: usize, to: usize| from != to && (i == from || i == to);
    let mut out = Vec::new();
    for r in r0..=r1 {
        for c in c0..=c1 {
            if options.keep_edges && (edge(r, r0, r1) || edge(c, c0, c1) || (r0 == r1 && c0 == c1)) {
                continue;
            }
            let (mut sum, mut wsum) = (0.0, 0.0);
            for dr in -down..=down {
                for dc in -across..=across {
                    let (rr, cc) = (r as i64 + dr, c as i64 + dc);
                    if rr < 0 || cc < 0 || rr >= rows || cc >= cols {
                        continue;
                    }
                    let w = (2 - dr.abs()) as f64 * (2 - dc.abs()) as f64;
                    if let Some(v) = map.value_at(image, rr as usize, cc as usize) {
                        sum += w * v;
                        wsum += w;
                    }
                }
            }
            if wsum == 0.0 {
                continue;
            }
            let smoothed = sum / wsum;
            let value = if share == 1.0 { Some(smoothed) } else { map.value_at(image, r, c).map(|now| now + (smoothed - now) * share) };
            out.extend(value.map(|v| (map.cell_offset(r, c), v)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(from: (usize, usize), to: (usize, usize)) -> Corners {
        Corners::new(CellPos::new(from.0, from.1), CellPos::new(to.0, to.1))
    }

    /// 5 columns by 4 rows of uneven values.
    fn example() -> (MapDef, Image) {
        let mut map = MapDef::new("Table", "e", 0, 5, 4, DataMode::U8);
        map.factor = 0.1;
        (map, Image::new((0..20u32).map(|i| (i * 37 % 101) as u8).collect()))
    }

    #[test]
    fn default_options_give_exactly_the_plain_smooth() {
        let (map, image) = example();
        for corners in [block((0, 0), (3, 4)), block((1, 1), (2, 3)), block((2, 0), (2, 4)), block((3, 4), (3, 4)), block((2, 3), (0, 1))] {
            assert_eq!(smooth_with(&map, &image, corners, &SmoothOptions::default()), smooth(&map, &image, corners));
        }
        // A NaN cell is left out of the mean and filled from its neighbours alike.
        let floats = MapDef::new("Float", "e", 0, 3, 1, DataMode::F32HiLo);
        let image = Image::new([1f32, f32::NAN, 4.].iter().flat_map(|v| v.to_be_bytes()).collect());
        let all = block((0, 0), (0, 2));
        assert_eq!(smooth_with(&floats, &image, all, &SmoothOptions::default()), smooth(&floats, &image, all));
        let half = smooth_with(&floats, &image, all, &SmoothOptions { strength: 50., ..Default::default() });
        assert_eq!(half.iter().map(|c| c.0).collect::<Vec<_>>(), [0, 8], "nothing to blend a NaN with");
    }

    #[test]
    fn strength_blends_between_the_current_and_the_smoothed_value() {
        let map = MapDef::new("Curve", "e", 0, 3, 1, DataMode::U8);
        let image = Image::new(vec![10, 50, 10]);
        let middle = |strength| smooth_with(&map, &image, block((0, 1), (0, 1)), &SmoothOptions { strength, ..Default::default() });
        for (strength, expected) in [(0., 50.), (25., 45.), (50., 40.), (100., 30.), (-5., 50.), (150., 30.)] {
            assert_eq!(middle(strength), [(1, expected)], "{strength} %");
        }
    }

    #[test]
    fn a_direction_ignores_the_neighbours_across_it() {
        let map = MapDef::new("Table", "e", 0, 3, 3, DataMode::U8);
        let image = Image::new(vec![0, 80, 0, 40, 20, 60, 0, 120, 0]);
        let centre = |along| smooth_with(&map, &image, block((1, 1), (1, 1)), &SmoothOptions { along, ..Default::default() })[0].1;
        assert_eq!(centre(Some(Along::Rows)), (40. + 2. * 20. + 60.) / 4.);
        assert_eq!(centre(Some(Along::Columns)), (80. + 2. * 20. + 120.) / 4.);
        assert_eq!(centre(None), (2. * (40. + 60. + 80. + 120.) + 4. * 20.) / 16.);
    }

    #[test]
    fn kept_edges_are_left_out_of_the_change() {
        let (map, image) = example();
        let options = SmoothOptions { keep_edges: true, ..Default::default() };
        let cells = |corners| smooth_with(&map, &image, corners, &options).iter().map(|c| c.0).collect::<Vec<_>>();
        assert_eq!(cells(block((0, 0), (3, 4))), [6, 7, 8, 11, 12, 13]);
        assert_eq!(cells(block((2, 0), (2, 4))), [11, 12, 13], "one row keeps its two ends");
        assert_eq!(cells(block((0, 2), (3, 2))), [7, 12], "one column keeps its two ends");
        assert!(cells(block((1, 1), (2, 2))).is_empty(), "every cell is an edge");
        assert!(cells(block((1, 1), (1, 1))).is_empty());
    }
}
