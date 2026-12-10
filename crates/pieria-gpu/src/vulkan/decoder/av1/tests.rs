use pieria_headers::av1::{FrameHeader, SequenceHeader, temporal_units};

use super::header::{mask, std_picture, std_sequence};
use super::*;

/// The first sequence header and frame header of an AV1 stream of `pieria-headers`' tests.
fn first_headers(name: &str) -> (SequenceHeader, FrameHeader) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/av1")
        .join(format!("{name}.obu"));
    let data = std::fs::read(path).unwrap();
    let limits = pieria_core::Limits::default();
    let mut stream = pieria_headers::av1::Stream::new();
    for unit in temporal_units(&data, &limits).unwrap() {
        if let Some(frame) = stream
            .temporal_unit(unit, &limits)
            .unwrap()
            .into_iter()
            .next()
        {
            return (stream.sequence().unwrap().clone(), frame.header);
        }
    }
    panic!("no frame in {name}");
}

#[test]
fn numbers_levels_as_the_headers_do() {
    assert_eq!(std_level(0), Some(0));
    assert_eq!(std_level(12), Some(12));
    assert_eq!(std_level(23), Some(23));
    assert_eq!(std_level(24), None);
    assert_eq!(std_level(31), Some(0));
}

#[test]
fn packs_flags_into_masks() {
    assert_eq!(mask(&[true, false, true]), 0b101);
    assert_eq!(mask(&[false; 8]), 0);
    assert_eq!(mask(&[true; 8]), 0xFF);
}

/// The sequence header's structure points at its colour configuration, and at its timing
/// information only where the header has one.
#[test]
fn describes_sequence_headers() {
    let (seq, _) = first_headers("grain");
    let s = std_sequence(&seq);
    // SAFETY: the pointer is to a structure in the box, alive here.
    let color = unsafe { &*s.header.pColorConfig };
    assert_eq!(color.BitDepth, 10);
    assert_eq!((color.subsampling_x, color.subsampling_y), (1, 1));
    assert!(s.header.pTimingInfo.is_null());
    assert_eq!(s.header.flags.film_grain_params_present(), 1);
    assert_eq!(s.header.max_frame_width_minus_1, 63);
    let (seq, _) = first_headers("timing");
    let s = std_sequence(&seq);
    assert!(!s.header.pTimingInfo.is_null());
}

/// A frame header's structure points at its tile layout, with as many entries as the layout
/// has, each tile's start in superblocks, and never applies film grain.
#[test]
fn describes_frame_headers() {
    let (_, h) = first_headers("tiles");
    let p = std_picture(&h, false);
    // SAFETY: the pointers are to structures and vectors in the box, alive here, each as long
    // as the layout says.
    let tiles = unsafe { &*p.info.pTileInfo };
    assert_eq!((tiles.TileCols, tiles.TileRows), (4, 2));
    // In superblocks: 64 by 64 samples, 16 4x4 blocks each way.
    // SAFETY: as above.
    let starts = unsafe { std::slice::from_raw_parts(tiles.pMiColStarts, 5) };
    assert_eq!(starts, [0, 1, 2, 3, 4]);
    let big = std_picture(&h, true);
    // SAFETY: as above, in the box `big`.
    let tiles = unsafe { &*big.info.pTileInfo };
    // SAFETY: as above.
    let starts = unsafe { std::slice::from_raw_parts(tiles.pMiColStarts, 5) };
    assert_eq!(starts, [0, 0, 1, 1, 2]);
    let (_, h) = first_headers("grain");
    assert!(h.film_grain.apply_grain);
    let p = std_picture(&h, false);
    assert_eq!(p.info.flags.apply_grain(), 0);
    assert!(!p.info.pFilmGrain.is_null());
}

/// A frame whose end doesn't fall on a superblock ends its last tile at the superblock that
/// holds its end: a frame 51 samples across, as a superres frame of the superres stream is, has
/// 14 4x4 columns, in one superblock.
#[test]
fn ends_the_last_tile_at_the_superblock_holding_the_frames_end() {
    let (_, mut h) = first_headers("superres");
    assert_eq!(h.tile_info.mi_col_starts, [0, 16]);
    h.tile_info.mi_col_starts = vec![0, 14];
    let p = std_picture(&h, false);
    // SAFETY: the pointers are to structures and vectors in the box, alive here, each as long
    // as the layout says: one column, so two entries.
    let tiles = unsafe { &*p.info.pTileInfo };
    // SAFETY: as above.
    let starts = unsafe { std::slice::from_raw_parts(tiles.pMiColStarts, 2) };
    assert_eq!(starts, [0, 1]);
}
