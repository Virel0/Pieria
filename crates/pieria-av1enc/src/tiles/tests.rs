use pieria_core::Limits;
use pieria_headers::av1::Stream as Reader;

use super::{Layout, Spacing, Tiling, size_bytes, tile_group};
use crate::encoder::{Encoder, Picture, Settings};

/// A flat key frame of `width` × `height` coded as `tiling` says, read back: the frame's tile
/// info, and each tile's offset and size.
fn read_back(
    width: u32,
    height: u32,
    tiling: &Tiling,
) -> (pieria_headers::av1::TileInfo, Vec<(usize, usize)>) {
    let settings = Settings {
        width,
        height,
        bit_depth: 8,
        quantizer: 200,
    };
    let encoder = Encoder::tiled(settings, tiling, &Limits::default()).unwrap();
    let (w, h) = (width as usize, height as usize);
    let y = vec![100u16; w * h];
    let c = vec![128u16; w.div_ceil(2) * h.div_ceil(2)];
    let coded = encoder
        .encode(&Picture {
            y: &y,
            u: &c,
            v: &c,
        })
        .unwrap();
    let frames = Reader::new()
        .temporal_unit(&coded.data, &Limits::default())
        .unwrap();
    assert_eq!(frames.len(), 1);
    let tiles = frames[0].tiles.iter().map(|t| (t.offset, t.size)).collect();
    (frames[0].header.tile_info.clone(), tiles)
}

fn starts(layout: &Layout) -> (Vec<u32>, Vec<u32>) {
    let c = layout.col_starts.iter().map(|&s| s as u32).collect();
    let r = layout.row_starts.iter().map(|&s| s as u32).collect();
    (c, r)
}

#[test]
fn uniform_tiles_read_back_where_the_layout_puts_them() {
    for (width, height, cols, rows) in [
        (64, 64, 0, 0),
        (320, 200, 1, 1),
        (320, 200, 2, 0),
        (320, 200, 7, 7),
        (200, 130, 1, 2),
        (65, 70, 1, 1),
    ] {
        let tiling = Tiling::uniform(cols, rows);
        let layout = Layout::new(width, height, &tiling).unwrap();
        let (info, tiles) = read_back(width, height, &tiling);
        assert!(info.uniform_tile_spacing_flag);
        assert_eq!(
            (info.mi_col_starts.clone(), info.mi_row_starts.clone()),
            starts(&layout),
            "{width} x {height}, {cols} {rows}"
        );
        assert_eq!(tiles.len(), layout.count());
        assert_eq!(info.num_tiles() as usize, layout.count());
    }
}

#[test]
fn uniform_tiles_are_held_to_what_the_frame_allows() {
    // 320 x 200 is 5 x 4 superblocks: at most 8 columns asked gives one a superblock.
    let layout = Layout::new(320, 200, &Tiling::uniform(7, 7)).unwrap();
    assert_eq!((layout.cols(), layout.count()), (5, 20));
    assert_eq!(layout.tile_bits(), 3 + 2);
    // A frame past 64 superblocks across needs two columns, whatever is asked.
    let layout = Layout::new(4160, 64, &Tiling::default()).unwrap();
    assert_eq!(layout.cols(), 2);
    assert_eq!(layout.rect(1).col_start, 33 * 16);
    // And one past 2304 superblocks in all needs two tiles.
    let layout = Layout::new(4096, 2368, &Tiling::default()).unwrap();
    assert_eq!(layout.count(), 2);
}

#[test]
fn tile_sizes_read_back_as_given() {
    for (width, height, columns, rows) in [
        (320, 200, vec![1, 4], vec![3, 1]),
        (320, 200, vec![2, 2, 1], vec![4]),
        (200, 130, vec![4], vec![1, 1, 1]),
        (65, 65, vec![1, 1], vec![1, 1]),
    ] {
        let tiling = Tiling {
            spacing: Spacing::Sizes {
                columns: columns.clone(),
                rows: rows.clone(),
            },
            ..Tiling::default()
        };
        let layout = Layout::new(width, height, &tiling).unwrap();
        let (info, tiles) = read_back(width, height, &tiling);
        assert!(!info.uniform_tile_spacing_flag);
        let widths: Vec<u32> = info
            .width_in_sbs_minus_1
            .iter()
            .map(|&w| u32::from(w) + 1)
            .collect();
        let heights: Vec<u32> = info
            .height_in_sbs_minus_1
            .iter()
            .map(|&h| u32::from(h) + 1)
            .collect();
        assert_eq!((widths, heights), (columns, rows));
        assert_eq!(
            (info.mi_col_starts.clone(), info.mi_row_starts.clone()),
            starts(&layout)
        );
        assert_eq!(tiles.len(), layout.count());
    }
}

#[test]
fn tile_sizes_the_frame_cant_take_are_refused() {
    let sizes = |columns: Vec<u32>, rows: Vec<u32>| Tiling {
        spacing: Spacing::Sizes { columns, rows },
        ..Tiling::default()
    };
    // 320 x 200 is 5 x 4 superblocks.
    for bad in [
        sizes(vec![1, 3], vec![4]),
        sizes(vec![5, 1], vec![4]),
        sizes(vec![0, 5], vec![4]),
        sizes(vec![5], vec![]),
        sizes(vec![], vec![4]),
    ] {
        assert!(Layout::new(320, 200, &bad).is_err(), "{bad:?}");
    }
    // A tile at most 64 superblocks wide.
    assert!(Layout::new(4160, 64, &sizes(vec![65], vec![1])).is_err());
    assert!(Layout::new(4160, 64, &sizes(vec![64, 1], vec![1])).is_ok());
    // No row taller than maxTileHeightSb: 4096 x 2368 is 64 x 37 superblocks and needs two
    // tiles (minLog2Tiles 1), so with one column of 64 a row is at most (2368 >> 2) / 64 = 9
    // tall.
    assert!(Layout::new(4096, 2368, &sizes(vec![64], vec![10, 27])).is_err());
    assert!(Layout::new(4096, 2368, &sizes(vec![64], vec![9, 9, 9, 9, 1])).is_ok());
}

#[test]
fn groups_share_the_tiles_in_order() {
    let tiling = |groups| Tiling {
        groups,
        ..Tiling::uniform(2, 1)
    };
    // 320 x 200: 3 columns of 2, 2 and 1 superblocks, by 2 rows.
    let layout = Layout::new(320, 200, &tiling(3)).unwrap();
    assert_eq!(layout.count(), 6);
    assert_eq!(layout.groups(), &[(0, 1), (2, 3), (4, 5)]);
    let layout = Layout::new(320, 200, &tiling(0)).unwrap();
    assert_eq!(layout.groups(), &[(0, 5)]);
    let layout = Layout::new(320, 200, &tiling(99)).unwrap();
    assert_eq!(layout.groups().len(), 6);
    // Each tile group OBU reads back with its tiles.
    let (info, tiles) = read_back(320, 200, &tiling(4));
    assert_eq!(info.num_tiles(), 6);
    assert_eq!(tiles.len(), 6);
}

#[test]
fn tile_sizes_take_as_few_bytes_as_the_largest_needs() {
    let layout = Layout::new(320, 200, &Tiling::uniform(1, 0)).unwrap();
    assert_eq!(layout.count(), 2);
    let tiles = |first: usize| vec![vec![7u8; first], vec![9u8; 70_000]];
    // Only the first tile's size is coded: the last of a group takes what is left.
    assert_eq!(size_bytes(&layout, &tiles(256)), Some(1));
    assert_eq!(size_bytes(&layout, &tiles(257)), Some(2));
    assert_eq!(size_bytes(&layout, &tiles(65_537)), Some(3));
    let mut out = Vec::new();
    tile_group(&layout, (0, 1), &tiles(300), 2, &mut out);
    // tile_start_and_end_present_flag 0 and alignment, then 299 in two bytes.
    assert_eq!(&out[..3], &[0, 43, 1]);
    assert_eq!(out.len(), 3 + 300 + 70_000);
}
