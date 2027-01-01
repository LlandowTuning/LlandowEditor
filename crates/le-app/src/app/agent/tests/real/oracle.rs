//! Independent checks for the real-file workshop before the editor approves a draft.
//! Use the unmodified file, the detector's layout and integer arithmetic throughout.
use le_core::{
    DataMode,
    maps::{AxisSource, MapDef},
    project::fsio::sha256_hex,
};
use serde_json::{Value, json};

fn word(image: &[u8], at: usize) -> u16 {
    u16::from_be_bytes(image[at..at + 2].try_into().unwrap())
}

fn points(image: &[u8], axis: &AxisSource, length: usize, start: usize, values: usize) -> [u16; 7] {
    let AxisSource::Memory { address, storage: DataMode::U16HiLo, signed: false, factor: 1.0, offset: 0.0, formula: None } = axis else {
        panic!("expected an unscaled, unsigned big-endian axis")
    };
    let at = usize::try_from(*address).unwrap();
    assert!(at + 2 * length <= values, "header axis must precede all map values");
    let all: Vec<_> = (0..length).map(|i| word(image, at + 2 * i)).collect();
    assert!(all.windows(2).all(|w| w[0] < w[1]));
    all[start..start + 7].try_into().unwrap()
}

// Each neighbour gets the opposite interval as its numerator. With equal
// spacing this gives 1:2:1. The 2D product is rounded only after summation.
fn weights(axis: &[u16; 7], i: usize) -> [u64; 3] {
    let left = u64::from(axis[i] - axis[i - 1]);
    let right = u64::from(axis[i + 1] - axis[i]);
    [right, left + right, left]
}

fn number(value: &Value) -> f64 {
    value.as_f64().or_else(|| value.as_str()?.parse().ok()).unwrap()
}

pub(super) fn verify(original: &[u8], map: &MapDef, summary: &Value) -> (Vec<u8>, Value) {
    assert_eq!(map.storage, DataMode::U16HiLo);
    assert!(!map.signed && map.bits.is_none() && !map.reciprocal && map.formula.is_none());
    assert_eq!((map.factor, map.offset, map.pre_offset), (1., 0., 0.));
    assert!(!map.transpose && !map.rows_reversed && !map.mirror_x && !map.mirror_y);
    assert_eq!((map.row_stride, map.cell_stride), (0, 0));
    let (height, width) = (map.rows as usize, map.columns as usize);
    let at = usize::try_from(map.address).unwrap();
    assert!((7..=64).contains(&height) && (7..=64).contains(&width));
    assert!(at + 2 * height * width <= original.len());

    let targets = summary["maps"].as_array().unwrap();
    assert_eq!(targets.len(), 1);
    let target = &targets[0];
    assert_eq!(target["name"], map.name);
    assert_eq!(target["byteOffset"], map.address);
    assert_eq!(target["changedBreakpoints"], 0);
    let steps = summary["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 3);
    let region = &steps[2]["selection"];
    let row = usize::try_from(region["rows"][0].as_u64().unwrap()).unwrap();
    let col = usize::try_from(region["columns"][0].as_u64().unwrap()).unwrap();
    assert!(row <= height - 7 && col <= width - 7);
    for (step, op, radius) in [(&steps[0], "add", 1usize), (&steps[1], "add", 0), (&steps[2], "smooth", 3)] {
        assert_eq!(step["map"], target["map"]);
        assert_eq!(step["op"], op);
        assert_eq!(step["selection"]["rows"], json!([row + 3 - radius, row + 3 + radius]));
        assert_eq!(step["selection"]["columns"], json!([col + 3 - radius, col + 3 + radius]));
    }
    assert_eq!(number(&steps[0]["value"]), 8.);
    assert_eq!(number(&steps[1]["value"]), 16.);
    assert_eq!(steps[0]["changedCells"], 9);
    assert_eq!(steps[1]["changedCells"], 1);
    let settings = &steps[2]["smoothing"];
    assert_eq!(settings["reference"], "original");
    assert_eq!(settings["along"], "both");
    assert_eq!(settings["spacing"], "axis");
    assert_eq!(settings["passes"], 1);
    assert_eq!(number(&settings["strength"]), 1.);
    assert_eq!(settings["lockEdges"], true);
    assert_eq!(settings["lockedCells"], 0);

    let x = points(original, &map.x_axis.source, width, col, at);
    let y = points(original, &map.y_axis.source, height, row, at);
    for (label, axis) in [("x", x), ("y", y)] {
        assert_eq!(region[label]["breakpoints"].as_array().unwrap().len(), 7);
        for (i, v) in axis.iter().enumerate() {
            assert_eq!(number(&region[label]["breakpoints"][i]), f64::from(*v));
        }
    }
    let offset = |r: usize, c: usize| {
        let (r, c) = (row + r, col + c);
        let index = if map.column_major { c * height + r } else { r * width + c };
        at + 2 * index
    };
    let before: [[u16; 7]; 7] = std::array::from_fn(|r| std::array::from_fn(|c| word(original, offset(r, c))));
    assert!(before.iter().flatten().all(|v| *v < 32768));
    let mut edited = before;
    for line in &mut edited[2..=4] {
        for v in &mut line[2..=4] {
            *v += 8;
        }
    }
    edited[3][3] += 16;

    let mut expected = original.to_vec();
    let mut smoothed = before;
    let mut deltas = [[0u16; 7]; 7];
    let mut changed_cells = 0usize;
    let mut rounded = 0usize;
    for r in 1..=5 {
        let wy = weights(&y, r);
        for c in 1..=5 {
            let wx = weights(&x, c);
            let denominator = wx.iter().sum::<u64>() * wy.iter().sum::<u64>();
            let mut numerator = 0u64;
            for (j, b) in wy.iter().enumerate() {
                for (i, a) in wx.iter().enumerate() {
                    let (rr, cc) = (r + j - 1, c + i - 1);
                    numerator += a * b * u64::from(edited[rr][cc] - before[rr][cc]);
                }
            }
            // MAP-6 rounds the absolute stored word to nearest, ties to even.
            // The parity of the delta alone cannot resolve a half step.
            let whole = numerator / denominator;
            let twice = 2 * (numerator % denominator);
            let odd = (u64::from(before[r][c]) + whole) % 2 == 1;
            let up = twice > denominator || (twice == denominator && odd);
            let delta = u16::try_from(whole + u64::from(up)).unwrap();
            rounded += usize::from(!numerator.is_multiple_of(denominator));
            changed_cells += usize::from(delta != 0);
            deltas[r][c] = delta;
            smoothed[r][c] += delta;
            let pos = offset(r, c);
            expected[pos..pos + 2].copy_from_slice(&smoothed[r][c].to_be_bytes());
        }
    }
    assert_eq!(deltas[3][3], 12);
    let changed_bytes = expected.iter().zip(original).filter(|(a, b)| a != b).count();
    let hash = sha256_hex(&expected);
    assert_eq!(summary["changedCells"], changed_cells);
    assert_eq!(target["changedCells"], changed_cells);
    assert_eq!(summary["changedBytes"], changed_bytes);
    assert_eq!(summary["sha256"], hash, "the complete independent reconstruction must match the preview");
    // Cross-check what the reviewer sees, too. A correct image digest alone
    // cannot establish that the preview reports the right logical coordinates.
    let listed = summary["changes"].as_array().unwrap();
    assert!(!listed.is_empty() && listed.len() <= changed_cells);
    let mut seen = [[false; 7]; 7];
    for item in listed {
        assert_eq!(item["map"], target["map"]);
        let r = usize::try_from(item["row"].as_u64().unwrap()).unwrap().checked_sub(row).unwrap();
        let c = usize::try_from(item["column"].as_u64().unwrap()).unwrap().checked_sub(col).unwrap();
        assert!(!seen[r][c] && deltas[r][c] > 0);
        seen[r][c] = true;
        assert_eq!(item["rawBefore"], before[r][c]);
        assert_eq!(item["rawAfter"], smoothed[r][c]);
        assert_eq!(number(&item["before"]), f64::from(before[r][c]));
        assert_eq!(number(&item["after"]), f64::from(smoothed[r][c]));
        assert_eq!(number(&item["delta"]), f64::from(deltas[r][c]));
    }
    let report = json!({
        "region":{"rows":[row,row+6],"columns":[col,col+6]},
        "x":x,"y":y,"original":before,"edited":edited,"smoothed":smoothed,"deltas":deltas,
        "changedCells":changed_cells,"changedBytes":changed_bytes,"changedBreakpoints":0,
        "fractionalTargets":rounded,"sha256":hash,
        "byteOffset":at,"columnMajor":map.column_major,
        "method":"Independent big-endian word reconstruction using exact integer weights and rounding the stored result to nearest, ties to even"
    });
    (expected, report)
}
