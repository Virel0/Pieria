//! The sums and squares of the CDEF direction process (7.15.2), [`costs`], and the direction and
//! variance they give, [`direction`].

use super::cdef::{HELD, REACH, Window};
use crate::util::at;

/// What the square of the sum of each line of a direction is multiplied by: 840 over how many
/// samples the line has, as `Div_Table` holds it, for the directions along rows or columns,
/// the diagonal ones and those between.
const STRAIGHT: [i32; 16] = [
    105, 105, 105, 105, 105, 105, 105, 105, 0, 0, 0, 0, 0, 0, 0, 0,
];
const DIAGONAL: [i32; 16] = [
    840, 420, 280, 210, 168, 140, 120, 105, 120, 140, 168, 210, 280, 420, 840, 0,
];
const BETWEEN: [i32; 16] = [
    420, 210, 140, 105, 105, 105, 105, 105, 140, 210, 420, 0, 0, 0, 0, 0,
];

/// `cost` of the CDEF direction process, for each direction, of a block's `rows`: its samples
/// as 8 bits, less 128.
pub(crate) fn costs(rows: &[[i16; 8]; 8]) -> [i32; 8] {
    #[cfg(target_arch = "x86_64")]
    if super::x86::has_sse41() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { super::x86::costs::costs(rows) };
    }
    #[cfg(target_arch = "aarch64")]
    if super::aarch64::has_neon() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { super::aarch64::costs::costs(rows) };
    }
    costs_twin(rows)
}

/// `yDir` of a block and its `var`, from `cost`.
#[inline(always)]
pub(crate) fn picked(cost: &[i32; 8]) -> (usize, i32) {
    // The first of the largest, without a branch, which no processor could foretell.
    let ranked = (0..8).rev().zip(cost);
    let best = ranked.fold(0, |best, (i, &c)| best.max(i64::from(c) << 3 | i));
    let (dir, best) = (7 - (best & 7) as usize, (best >> 3) as i32);
    (dir, (best - at(cost, (dir + 4) & 7)) >> 10)
}

/// The CDEF direction process for the 8x8 block of 8-bit samples whose first is `x` across the
/// first block's row of `window`: `yDir` and `var`.
#[inline]
pub(crate) fn direction(window: &Window<u8>, x: usize) -> (usize, i32) {
    #[cfg(target_arch = "x86_64")]
    if super::x86::has_sse41() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { super::x86::costs::direction(window, x) };
    }
    picked(&costs(&centred(window, x)))
}

/// [`direction`] in plain Rust.
#[cfg(any(test, feature = "twins"))]
pub(crate) fn direction_twin(window: &Window<u8>, x: usize) -> (usize, i32) {
    picked(&costs_twin(&centred(window, x)))
}

/// The rows of the 8x8 block `x` across `window`, less 128, as [`costs`] takes them.
#[inline(always)]
fn centred(window: &Window<u8>, x: usize) -> [[i16; 8]; 8] {
    let mut rows = [[0; 8]; 8];
    for (to, from) in rows.iter_mut().zip(window.iter().skip(REACH)) {
        if let Some(from) = from.get(x..).and_then(|from| from.first_chunk::<8>()) {
            *to = from.map(|s| i16::from(s ^ HELD) - 128);
        }
    }
    rows
}

/// Adds eight values to those of `line` from `from` on.
#[inline(always)]
fn add_eight(line: &mut [i16; 16], from: usize, values: &[i16; 8]) {
    let line = line.get_mut(from..).and_then(|line| line.first_chunk_mut());
    let line: Option<&mut [i16; 8]> = line;
    if let Some(line) = line {
        line.iter_mut().zip(values).for_each(|(p, &v)| *p += v);
    }
}

/// [`costs`] in plain Rust.
pub(crate) fn costs_twin(rows: &[[i16; 8]; 8]) -> [i32; 8] {
    // The sums of the samples along each line of each direction. No sum of eight samples of 8
    // bits leaves 16.
    let mut partial = [[0i16; 16]; 8];
    for (i, &row) in rows.iter().enumerate() {
        let [a, b, c, d, e, f, g, h] = row;
        let pairs = [a + b, c + d, e + f, g + h, 0, 0, 0, 0];
        let pairs_back = [g + h, e + f, c + d, a + b, 0, 0, 0, 0];
        let back = [h, g, f, e, d, c, b, a];
        let [p0, p1, p2, p3, p4, p5, p6, p7] = &mut partial;
        add_eight(p0, i, &row);
        add_eight(p1, i, &pairs);
        p2.iter_mut()
            .skip(i)
            .take(1)
            .for_each(|p| *p = row.iter().sum());
        add_eight(p3, i, &pairs_back);
        add_eight(p4, i, &back);
        add_eight(p5, 3 - i / 2, &row);
        add_eight(p6, 0, &row);
        add_eight(p7, i / 2, &row);
    }
    let mut cost = [0i32; 8];
    for (d, (cost, line)) in cost.iter_mut().zip(&partial).enumerate() {
        let weights = match d {
            2 | 6 => &STRAIGHT,
            0 | 4 => &DIAGONAL,
            _ => &BETWEEN,
        };
        for (&p, &weight) in line.iter().zip(weights) {
            *cost += i32::from(p) * i32::from(p) * weight;
        }
    }
    cost
}
