//! Scan orders (ITU-T H.265, 6.5.3 to 6.5.5): the order a transform block's sub-blocks and a
//! sub-block's coefficients are coded in.

/// The up-right diagonal scan of a block `size` across (6.5.3): each entry (x, y).
const fn diagonal<const N: usize>(size: usize) -> [[u8; 2]; N] {
    let mut out = [[0; 2]; N];
    let (mut i, mut x, mut y) = (0, 0isize, 0isize);
    while i < N {
        while y >= 0 {
            if (x as usize) < size && (y as usize) < size {
                #[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
                {
                    out[i] = [x as u8, y as u8];
                }
                i += 1;
            }
            y -= 1;
            x += 1;
        }
        y = x;
        x = 0;
    }
    out
}

/// The order of a 4x4 block's coefficients, as [`positions`] gives it, worked out at compile
/// time.
pub(crate) const fn within(scan_idx: usize) -> [[u8; 2]; 16] {
    match scan_idx {
        1 => traverse(4, false),
        2 => traverse(4, true),
        _ => diagonal(4),
    }
}

/// The horizontal scan (6.5.4), or with `transposed` the vertical one (6.5.5).
const fn traverse<const N: usize>(size: usize, transposed: bool) -> [[u8; 2]; N] {
    let mut out = [[0; 2]; N];
    let mut i = 0;
    while i < N {
        let (a, b) = ((i % size) as u8, (i / size) as u8);
        #[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
        {
            out[i] = if transposed { [b, a] } else { [a, b] };
        }
        i += 1;
    }
    out
}

static DIAGONAL_1: [[u8; 2]; 1] = [[0; 2]];
static DIAGONAL_2: [[u8; 2]; 4] = diagonal(2);
static DIAGONAL_4: [[u8; 2]; 16] = diagonal(4);
static DIAGONAL_8: [[u8; 2]; 64] = diagonal(8);
static HORIZONTAL_2: [[u8; 2]; 4] = traverse(2, false);
static HORIZONTAL_4: [[u8; 2]; 16] = traverse(4, false);
static VERTICAL_2: [[u8; 2]; 4] = traverse(2, true);
static VERTICAL_4: [[u8; 2]; 16] = traverse(4, true);

/// Where each place, by `y << 3 | x`, comes in the order `list`; 255 for none.
const fn places<const N: usize>(list: &[[u8; 2]; N]) -> [u8; 64] {
    let mut out = [255; 64];
    let mut i = 0;
    while i < N {
        #[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
        {
            let [x, y] = list[i];
            out[(y as usize) << 3 | x as usize] = i as u8;
        }
        i += 1;
    }
    out
}

static PLACES_1: [u8; 64] = places(&diagonal::<1>(1));
static PLACES_2: [[u8; 64]; 3] = [
    places(&diagonal::<4>(2)),
    places(&traverse::<4>(2, false)),
    places(&traverse::<4>(2, true)),
];
static PLACES_4: [[u8; 64]; 3] = [
    places(&diagonal::<16>(4)),
    places(&traverse::<16>(4, false)),
    places(&traverse::<16>(4, true)),
];
static PLACES_8: [u8; 64] = places(&diagonal::<64>(8));

/// Where the coefficient at (`x`, `y`) of a 4x4 block comes in [`positions`].
pub(crate) fn place(scan_idx: usize, x: usize, y: usize) -> Option<usize> {
    find(PLACES_4.get(scan_idx)?, x, y)
}

/// Where the sub-block at (`x`, `y`) comes in [`sub_blocks`].
pub(crate) fn sub_block_place(log2: u32, scan_idx: usize, x: usize, y: usize) -> Option<usize> {
    let table = match log2 {
        2 => &PLACES_1,
        3 => PLACES_2.get(scan_idx)?,
        4 => PLACES_4.first()?,
        _ => &PLACES_8,
    };
    find(table, x, y)
}

fn find(table: &[u8; 64], x: usize, y: usize) -> Option<usize> {
    let &i = table.get(y << 3 | x)?;
    (i < 255 && x < 8).then_some(usize::from(i))
}

/// The order of the coefficients of a 4x4 block, or of its entries in the bitstream's order
/// for a scaling list: `scan_idx` 0 diagonal, 1 horizontal, 2 vertical.
pub(crate) fn positions(scan_idx: usize) -> &'static [[u8; 2]; 16] {
    match scan_idx {
        1 => &HORIZONTAL_4,
        2 => &VERTICAL_4,
        _ => &DIAGONAL_4,
    }
}

/// The order of the 4x4 sub-blocks of a transform block `1 << log2` samples across.
pub(crate) fn sub_blocks(log2: u32, scan_idx: usize) -> &'static [[u8; 2]] {
    match (log2, scan_idx) {
        (2, _) => &DIAGONAL_1,
        (3, 1) => &HORIZONTAL_2,
        (3, 2) => &VERTICAL_2,
        (3, _) => &DIAGONAL_2,
        (4, _) => &DIAGONAL_4,
        _ => &DIAGONAL_8,
    }
}

/// The diagonal scan of an 8x8 block, the order scaling lists of 8x8 and more are coded in.
pub(crate) fn diagonal_8() -> &'static [[u8; 2]; 64] {
    &DIAGONAL_8
}

#[cfg(test)]
mod tests;
