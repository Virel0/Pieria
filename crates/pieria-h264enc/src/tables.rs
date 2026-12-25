//! Fixed tables of ITU-T H.264 the encoding stages share: the scans, the order of blocks in a
//! macroblock, and the chroma quantiser.

/// The zig-zag scan of a 4x4 block (table 8-13): the raster position, `4 * row + column`, of
/// each coefficient in the order the bitstream codes them.
pub(crate) const ZIGZAG_4X4: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

/// The zig-zag scan of an 8x8 block (table 8-14): raster positions, `8 * row + column`.
pub(crate) const ZIGZAG_8X8: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// The place of each 4x4 luma block (`luma4x4BlkIdx`, 6.4.3) in its macroblock, in 4x4 blocks
/// across and down.
pub(crate) const BLOCK_XY: [(usize, usize); 16] = [
    (0, 0),
    (1, 0),
    (0, 1),
    (1, 1),
    (2, 0),
    (3, 0),
    (2, 1),
    (3, 1),
    (0, 2),
    (1, 2),
    (0, 3),
    (1, 3),
    (2, 2),
    (3, 2),
    (2, 3),
    (3, 3),
];

/// The highest quantisation parameter at 8 bits.
pub(crate) const MAX_QP: u8 = 51;

/// `QPC` for `qPI` from 30 to 51 (table 8-15); below 30 it is `qPI` itself.
const CHROMA_QP: [u8; 22] = [
    29, 30, 31, 32, 32, 33, 34, 34, 35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39,
];

/// The chroma QP for luma QP `qp`, 0 to 51, with no offset (8.5.8 and table 8-15).
pub(crate) fn chroma_qp(qp: u8) -> u8 {
    match qp.checked_sub(30) {
        Some(i) => CHROMA_QP.get(usize::from(i)).copied().unwrap_or(39),
        None => qp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_visit_every_place_once() {
        let mut four = ZIGZAG_4X4;
        four.sort_unstable();
        assert!(four.iter().enumerate().all(|(i, &p)| i == usize::from(p)));
        let mut eight = ZIGZAG_8X8;
        eight.sort_unstable();
        assert!(eight.iter().enumerate().all(|(i, &p)| i == usize::from(p)));
        let mut blocks = BLOCK_XY.map(|(x, y)| 4 * y + x);
        blocks.sort_unstable();
        assert!(blocks.iter().enumerate().all(|(i, &p)| i == p));
    }

    #[test]
    fn chroma_follows_luma_up_to_29_and_lags_after() {
        assert_eq!(chroma_qp(0), 0);
        assert_eq!(chroma_qp(29), 29);
        assert_eq!(chroma_qp(30), 29);
        assert_eq!(chroma_qp(51), 39);
    }
}
