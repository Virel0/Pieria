//! What a place holds, against the specification's listings.

use super::*;
use crate::consts::{tx_height, tx_width, txtype};
use crate::util::idx;

/// `get_scan( txSz )` as listed.
fn listed(tx_size: usize, tx_type: usize) -> &'static [u16] {
    use tables::*;
    let (w, h) = (tx_width(tx_size), tx_height(tx_size));
    let class = tx_class(tx_type);
    let of = |default: &'static [u16], row: &'static [u16], col: &'static [u16]| match class {
        2 => row,
        1 => col,
        _ => default,
    };
    match (w, h) {
        (16, 64) => &DEFAULT_SCAN_16X32,
        (64, 16) => &DEFAULT_SCAN_32X16,
        (4, 4) => of(&DEFAULT_SCAN_4X4, &MROW_SCAN_4X4, &MCOL_SCAN_4X4),
        (4, 8) => of(&DEFAULT_SCAN_4X8, &MROW_SCAN_4X8, &MCOL_SCAN_4X8),
        (8, 4) => of(&DEFAULT_SCAN_8X4, &MROW_SCAN_8X4, &MCOL_SCAN_8X4),
        (8, 8) => of(&DEFAULT_SCAN_8X8, &MROW_SCAN_8X8, &MCOL_SCAN_8X8),
        (8, 16) => of(&DEFAULT_SCAN_8X16, &MROW_SCAN_8X16, &MCOL_SCAN_8X16),
        (16, 8) => of(&DEFAULT_SCAN_16X8, &MROW_SCAN_16X8, &MCOL_SCAN_16X8),
        (16, 16) => of(&DEFAULT_SCAN_16X16, &MROW_SCAN_16X16, &MCOL_SCAN_16X16),
        (4, 16) => of(&DEFAULT_SCAN_4X16, &MROW_SCAN_4X16, &MCOL_SCAN_4X16),
        (16, 4) => of(&DEFAULT_SCAN_16X4, &MROW_SCAN_16X4, &MCOL_SCAN_16X4),
        (16, 32) => &DEFAULT_SCAN_16X32,
        (32, 16) => &DEFAULT_SCAN_32X16,
        (8, 32) => &DEFAULT_SCAN_8X32,
        (32, 8) => &DEFAULT_SCAN_32X8,
        _ => &DEFAULT_SCAN_32X32,
    }
}

/// What `get_coeff_base_ctx( … )` adds to the sum of the levels at (`row`, `col`), unless it
/// gives 0 for the first coefficient whatever the sum.
fn base_offset(tx_size: usize, class: usize, row: usize, col: usize) -> usize {
    match class {
        0 => {
            let at = (tx_size * 5 + row.min(4)) * 5 + col.min(4);
            idx(&tables::COEFF_BASE_CTX_OFFSET, at)
        }
        2 => idx(&tables::COEFF_BASE_POS_CTX_OFFSET, row.min(2)),
        _ => idx(&tables::COEFF_BASE_POS_CTX_OFFSET, col.min(2)),
    }
}

/// What the context of `coeff_br` adds to it.
fn br_offset(class: usize, row: usize, col: usize) -> usize {
    if row == 0 && col == 0 {
        return 0;
    }
    let near = match class {
        0 => row < 2 && col < 2,
        1 => col == 0,
        _ => row == 0,
    };
    if near { 7 } else { 14 }
}

#[test]
fn a_place_holds_what_is_listed() {
    let mut classes = [0; 3];
    for tx_size in 0..tx::SIZES_ALL {
        let side = tx_width(tx_size).max(tx_height(tx_size));
        for tx_type in txtype::DCT_DCT..=txtype::H_FLIPADST {
            // Longer sides have no transforms of one way.
            if side > 16 && tx_class(tx_type) != 0 {
                continue;
            }
            let (places, class) = scan(tx_size, tx_type);
            assert_eq!(class, tx_class(tx_type));
            classes[class] += 1;
            let listed = listed(tx_size, tx_type);
            assert_eq!(places.len(), listed.len());
            let w = tx_width(tx_size).min(32);
            for (place, &pos) in places.iter().zip(listed) {
                let (row, col) = (usize::from(pos) / w, usize::from(pos) % w);
                assert_eq!(place.coef(), col * COEF_SIDE + row);
                assert_eq!(place.level(), row * LEVELS_STRIDE + col);
                let base = base_offset(tx_size, class, row, col);
                assert_eq!(place.base(), base, "{tx_size} {row} {col}");
                assert_eq!(place.br(), br_offset(class, row, col));
                let held = place.with(15);
                assert_eq!((held.coef(), held.level()), (place.coef(), place.level()));
                assert_eq!(held.held(), 15);
            }
        }
    }
    assert!(classes.iter().all(|&n| n > 20), "{classes:?}");
}

#[test]
fn a_size_without_the_scan_has_the_default_one() {
    assert_eq!(scan(tx::T32X32, txtype::V_DCT), scan(tx::T32X32, 0));
    assert_eq!(scan(tx::SIZES_ALL, 0), (&[][..], 0));
}
