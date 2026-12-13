//! The tables T.81 gives: the zig-zag order of a block's coefficients (figure A.6) and the
//! example quantization tables of annex K (tables K.1 and K.2), which most JPEG files scale.

/// Where each coefficient in zig-zag order sits in a block stored row by row: the walk along
/// the anti-diagonals of figure A.6, down the odd ones and up the even ones.
pub(crate) const ZIGZAG: [u8; 64] = zigzag();

#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; at counts the 64 places once each"
)]
const fn zigzag() -> [u8; 64] {
    let mut order = [0_u8; 64];
    let mut at = 0;
    let mut sum = 0;
    while sum < 15 {
        // Rows from the top of this anti-diagonal to its bottom.
        let first = if sum < 8 { 0 } else { sum - 7 };
        let last = if sum < 8 { sum } else { 7 };
        let mut step = 0;
        while step <= last - first {
            let row = if sum % 2 == 1 {
                first + step
            } else {
                last - step
            };
            let column = sum - row;
            order[at] = (row * 8 + column) as u8;
            at += 1;
            step += 1;
        }
        sum += 1;
    }
    order
}

/// Table K.1, for luminance, row by row.
pub(crate) const LUMA: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, //
    12, 12, 14, 19, 26, 58, 60, 55, //
    14, 13, 16, 24, 40, 57, 69, 56, //
    14, 17, 22, 29, 51, 87, 80, 62, //
    18, 22, 37, 56, 68, 109, 103, 77, //
    24, 35, 55, 64, 81, 104, 113, 92, //
    49, 64, 78, 87, 103, 121, 120, 101, //
    72, 92, 95, 98, 112, 100, 103, 99,
];

/// Table K.2, for chrominance, row by row.
pub(crate) const CHROMA: [u8; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, //
    18, 21, 26, 66, 99, 99, 99, 99, //
    24, 26, 56, 99, 99, 99, 99, 99, //
    47, 66, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99,
];

/// `table` scaled to `percent` of its values, each rounded to the nearest whole number and
/// kept within 1 to 255, the range of a table of 8-bit entries (B.2.4.1).
pub(crate) fn scaled(table: &[u8; 64], percent: u16) -> [u8; 64] {
    table.map(|q| {
        let v = (u32::from(q) * u32::from(percent) + 50) / 100;
        v.clamp(1, 255) as u8
    })
}

#[cfg(test)]
mod tests;
