//! Tile scan, tile numbers and decoding order against 6.5.1 and 6.5.2.

use pieria_core::Limits;
use pieria_headers::hevc::{parse_picture, parse_sequence};

use super::*;
use crate::craft::{Config, parameter_sets};

fn layout(config: &Config) -> Layout {
    let sets = parameter_sets(config);
    let limits = Limits::default();
    let sps = parse_sequence(&sets[1], &limits).unwrap();
    let pps = parse_picture(&sets[2], &sps).unwrap();
    Layout::new(&sps, &pps, &limits).unwrap()
}

#[test]
fn without_tiles_tile_scan_is_raster_scan() {
    let l = layout(&Config {
        size: [80, 48],
        ..Config::default()
    });
    assert_eq!((l.ctbs_wide, l.ctbs_high, l.ctbs()), (5, 3, 15));
    assert_eq!(l.rs_to_ts, (0..15).collect::<Vec<u32>>());
    assert!(l.tile.iter().all(|&t| t == 0));
    assert_eq!(l.starts_tile.iter().filter(|&&s| s).count(), 1);
    // Every row's first block starts a row.
    let rows: Vec<usize> = (0..15).filter(|&i| l.starts_row[i]).collect();
    assert_eq!(rows, [0, 5, 10]);
}

#[test]
fn tiles_are_scanned_one_after_another() {
    // Five blocks by three, in columns of 2 and 3 and rows of 1 and 2.
    let l = layout(&Config {
        size: [80, 48],
        columns: vec![2, 3],
        rows: vec![1, 2],
        ..Config::default()
    });
    #[rustfmt::skip]
    let want_ts = [
        0, 1,   2, 3, 4,
        5, 6,   9, 10, 11,
        7, 8,   12, 13, 14,
    ];
    assert_eq!(l.rs_to_ts, want_ts);
    for (rs, &ts) in want_ts.iter().enumerate() {
        assert_eq!(l.ts_to_rs[ts as usize] as usize, rs);
    }
    #[rustfmt::skip]
    let want_tile = [
        0, 0,   1, 1, 1,
        2, 2,   3, 3, 3,
        2, 2,   3, 3, 3,
    ];
    assert_eq!(l.tile, want_tile);
    let starts: Vec<usize> = (0..15).filter(|&i| l.starts_tile[i]).collect();
    assert_eq!(starts, [0, 2, 5, 7]);
    let rows: Vec<usize> = (0..15).filter(|&i| l.starts_row[i]).collect();
    assert_eq!(rows, [0, 2, 5, 7, 10, 12]);
}

#[test]
fn uniform_tiles_follow_6_3() {
    // Seven blocks in three columns: ((i + 1) * 7) / 3 - (i * 7) / 3 = 2, 2, 3.
    let l = layout(&Config {
        size: [112, 32],
        uniform: Some([3, 1]),
        ..Config::default()
    });
    assert_eq!(l.tile[..7], [0, 0, 1, 1, 2, 2, 2]);
}

#[test]
fn decoding_order_is_z_scan_within_a_block_and_tile_scan_between() {
    let l = layout(&Config {
        size: [64, 32],
        ctb_log2: 5,
        columns: vec![1, 1],
        rows: vec![1],
        ..Config::default()
    });
    // Within a coding tree block: the four 16x16 quarters in z order, and 4x4 blocks within.
    assert!(l.z(0, 0) < l.z(4, 0));
    assert!(l.z(4, 0) < l.z(0, 4));
    assert!(l.z(12, 12) < l.z(16, 0));
    assert!(l.z(16, 0) < l.z(0, 16));
    assert!(l.z(31, 15) < l.z(0, 16));
    assert_eq!(l.z(5, 6), l.z(4, 4));
    // The block to the right comes after all of this one.
    assert!(l.z(31, 31) < l.z(32, 0));
    assert_eq!(l.ctb_at(33, 31), 1);
}
