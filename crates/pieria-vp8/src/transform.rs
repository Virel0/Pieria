//! The inverse transforms (RFC 6386, 14.3 and 14.4), whose results are added to the samples
//! predicted.
//!
//! Every number is held in 16 bits and wraps past them, as registers of such numbers do: the
//! specification keeps what it stores in 16 bits, and no stream an encoder makes goes past them.

/// The inverse Walsh-Hadamard transform of a second-order block: the first coefficient of each of
/// the luma's blocks.
pub(crate) fn second_order(c: &[i16; 16]) -> [i16; 16] {
    let turn = |a: i16, b: i16, c: i16, d: i16| {
        let (outer, inner) = (a.wrapping_add(d), b.wrapping_add(c));
        let (across, within) = (a.wrapping_sub(d), b.wrapping_sub(c));
        [
            outer.wrapping_add(inner),
            across.wrapping_add(within),
            outer.wrapping_sub(inner),
            across.wrapping_sub(within),
        ]
    };
    let [r0, r1, r2, r3] = *c.as_chunks::<4>().0 else {
        return *c;
    };
    let mut columns = [[0; 4]; 4];
    let each = r0.into_iter().zip(r1).zip(r2).zip(r3);
    for (column, (((a, b), c), d)) in columns.iter_mut().zip(each) {
        *column = turn(a, b, c, d);
    }
    let [c0, c1, c2, c3] = columns;
    let mut out = [0; 16];
    let rows = c0.into_iter().zip(c1).zip(c2).zip(c3);
    for (row, (((a, b), c), d)) in out.as_chunks_mut::<4>().0.iter_mut().zip(rows) {
        *row = turn(a, b, c, d).map(|v| v.wrapping_add(3) >> 3);
    }
    out
}

/// `v` times the square root of 2 and the cosine of an eighth of a half turn.
#[inline(always)]
fn by_cos(v: i16) -> i16 {
    v.wrapping_add(((i32::from(v) * 20091) >> 16) as i16)
}

/// `v` times the square root of 2 and the sine of the same.
#[inline(always)]
fn by_sin(v: i16) -> i16 {
    ((i32::from(v) * 35468) >> 16) as i16
}

/// Four numbers transformed.
#[inline(always)]
fn turn([a, b, c, d]: [i16; 4]) -> [i16; 4] {
    let (sum, difference) = (a.wrapping_add(c), a.wrapping_sub(c));
    let odd = by_sin(b).wrapping_sub(by_cos(d));
    let even = by_cos(b).wrapping_add(by_sin(d));
    [
        sum.wrapping_add(even),
        difference.wrapping_add(odd),
        difference.wrapping_sub(odd),
        sum.wrapping_sub(even),
    ]
}

/// The inverse transform of a block, its rows one after another.
pub(crate) fn residue(c: &[i16; 16]) -> [i16; 16] {
    let [r0, r1, r2, r3] = *c.as_chunks::<4>().0 else {
        return *c;
    };
    let mut columns = [[0; 4]; 4];
    let each = r0.into_iter().zip(r1).zip(r2).zip(r3);
    for (column, (((a, b), c), d)) in columns.iter_mut().zip(each) {
        *column = turn([a, b, c, d]);
    }
    let [c0, c1, c2, c3] = columns;
    let mut out = [0; 16];
    let rows = c0.into_iter().zip(c1).zip(c2).zip(c3);
    for (row, (((a, b), c), d)) in out.as_chunks_mut::<4>().0.iter_mut().zip(rows) {
        // The rounding goes to the first number, which each result has once.
        *row = turn([a.wrapping_add(4), b, c, d]).map(|v| v >> 3);
    }
    out
}

/// Adds the inverse transform of `c` to the 4x4 samples of `plane` from `at`, whose lines are
/// `stride` apart.
pub(crate) fn add(c: &[i16; 16], plane: &mut [u8], at: usize, stride: usize) {
    let residue = residue(c);
    let lines = plane.get_mut(at..).unwrap_or_default();
    let lines = lines.chunks_mut(stride.max(1));
    for (line, row) in lines.zip(residue.as_chunks::<4>().0) {
        for (sample, &r) in line.iter_mut().zip(row) {
            *sample = i16::from(*sample).saturating_add(r).clamp(0, 255) as u8;
        }
    }
}

/// [`add`] for `N` blocks side by side of whose coefficients only the first, `firsts`, aren't 0.
pub(crate) fn add_firsts<const N: usize>(
    firsts: &[i16; N],
    plane: &mut [u8],
    at: usize,
    stride: usize,
) {
    let lines = plane.get_mut(at..).unwrap_or_default();
    for line in lines.chunks_mut(stride.max(1)).take(4) {
        for (samples, first) in line.as_chunks_mut::<4>().0.iter_mut().zip(firsts) {
            let r = first.wrapping_add(4) >> 3;
            *samples = samples.map(|sample| (i16::from(sample) + r).clamp(0, 255) as u8);
        }
    }
}

#[cfg(test)]
mod tests;
