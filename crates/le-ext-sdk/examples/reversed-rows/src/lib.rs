//! A synthetic fixture with ascending breakpoints and descending stored rows.

use le_ext_sdk::{Context, NewAxis, NewMap, Storage, plugin, propose_map, read_image};

fn run(ctx: &Context) -> Result<(), String> {
    const Y: [u8; 6] = [0x03, 0xe8, 0x07, 0xd0, 0x0b, 0xb8]; // 1000, 2000, 3000
    const CELLS: [u8; 12] = [0, 50, 0, 51, 0, 30, 0, 31, 0, 10, 0, 11];
    if ctx.file_len < 0x2c || read_image(0x10, Y.len())? != Y || read_image(0x20, CELLS.len())? != CELLS {
        return Ok(());
    }
    let mut map = NewMap::new("Reversed rows", 0x20, 2, 3, Storage::U16HiLo);
    map.y_axis = Some(NewAxis::at(0x10, Storage::U16HiLo));
    map.rows_reversed = true;
    propose_map(&map)
}

plugin!(run);
