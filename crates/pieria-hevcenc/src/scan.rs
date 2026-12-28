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

/// The order of the coefficients of a 4x4 block, or of its entries in the bitstream's order
/// for a scaling list: `scan_idx` 0 diagonal, 1 horizontal, 2 vertical.
pub(crate) fn positions(scan_idx: usize) -> &'static [[u8; 2]; 16] {
    match scan_idx {
        1 => &HORIZONTAL_4,
        2 => &VERTICAL_4,
        _ => &DIAGONAL_4,
    }
}

/// The levels of a sub-block, given as its lines, in the order of `scan_idx`, and a bit for each
/// that isn't zero.
pub(crate) fn gathered_twin(lines: [&[i16; 4]; 4], scan_idx: usize) -> ([i16; 16], u32) {
    let (mut out, mut there) = ([0; 16], 0);
    if lines.iter().all(|line| **line == [0; 4]) {
        return (out, there);
    }
    for (n, (to, [x, y])) in out.iter_mut().zip(positions(scan_idx)).enumerate() {
        let line = lines.get(usize::from(*y));
        *to = line
            .and_then(|line| line.get(usize::from(*x)))
            .copied()
            .unwrap_or(0);
        there |= u32::from(*to != 0) << n;
    }
    (out, there)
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
