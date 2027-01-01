/// How many columns and rows a map has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GridSize {
    pub columns: u32,
    pub rows: u32,
}

impl GridSize {
    pub const fn new(columns: u32, rows: u32) -> GridSize {
        GridSize { columns, rows }
    }
}

/// Sizes maps often have, offered when nothing better is known.
pub const COMMON_SIZES: [GridSize; 12] = [
    GridSize::new(1, 1),
    GridSize::new(8, 1),
    GridSize::new(16, 1),
    GridSize::new(6, 6),
    GridSize::new(8, 8),
    GridSize::new(10, 10),
    GridSize::new(12, 12),
    GridSize::new(16, 8),
    GridSize::new(12, 16),
    GridSize::new(16, 12),
    GridSize::new(16, 16),
    GridSize::new(20, 16),
];
