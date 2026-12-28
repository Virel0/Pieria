//! The CDEF filter process (7.15.3) for a block of one plane, in 16-bit lanes: samples have 10
//! bits at most, a strength 60 at most and a tap 4, so no sum leaves them. Blocks of 4 samples
//! a row are filtered two rows at a time. A block of bytes with none of the samples around it
//! outside the frame has a filter of its own, on sixteen samples at a time ([`filter_bytes`]).
//!
//! And the sums and squares of the CDEF direction process (7.15.2), [`costs`].

use crate::util::at;

/// What stands for a sample that isn't in the frame. `constrain( )` gives 0 for its
/// difference from any sample, whatever the strength; it is larger than any sample as an
/// unsigned number and smaller as a signed one, so neither limit takes it up; and its
/// difference from a sample stays within 16 bits.
pub(crate) const ABSENT: u16 = 0xc000;

/// The samples a block is filtered from: rows `stride` apart in `lines`, the block's first
/// sample at `from`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Block<'a> {
    pub(crate) lines: &'a [u16],
    pub(crate) stride: usize,
    pub(crate) from: usize,
    /// Its rows, 8 at most.
    pub(crate) height: usize,
}

/// The taps that share a strength: how far the samples `N` of them take lie from the one
/// filtered, on one side (each has another as far on the other side), for each of the two
/// weights.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taps<const N: usize> {
    pub(crate) places: [[isize; N]; 2],
    pub(crate) weights: [i16; 2],
    pub(crate) strength: u16,
    /// The damping less the strength's logarithm.
    pub(crate) shift: u32,
}

/// How far past a block the filter reads.
pub(crate) const REACH: usize = 2;

/// How far apart the rows of a [`Window`] are, and how many it has.
pub(crate) const SIDE: usize = 16;
pub(crate) const ROWS: usize = 12;

/// A block of up to 8 by 8 samples, the first [`REACH`] rows down and samples across, among
/// those around it. What follows in each row may be anything.
pub(crate) type Window<T> = [[T; SIDE]; ROWS];

/// A block's rows after the filter.
pub(crate) type Rows = [[u16; 8]; 8];

/// `W` samples from place `at` of `lines`, or absent ones where it ends.
#[inline(always)]
pub(super) fn samples<const W: usize>(lines: &[u16], at: usize) -> &[u16; W] {
    let from = lines.get(at..).and_then(|lines| lines.first_chunk());
    from.unwrap_or(const { &[ABSENT; W] })
}

/// Filters `block`, `W` samples wide (4 or 8), with the primary taps `pri` if `PRI` and the
/// secondary ones `sec` if `SEC`, into the first samples of the rows of `out`.
///
/// With one of the two alone the limits are left out: the taps of either sum to 12 of 16, so
/// the result lies among the samples it was made of.
pub(crate) fn filter<const W: usize, const PRI: bool, const SEC: bool>(
    block: &Block<'_>,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut Rows,
) {
    #[cfg(target_arch = "x86_64")]
    if super::x86::has_sse41() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { super::x86::cdef::filter::<W, PRI, SEC>(block, pri, sec, out) };
    }
    #[cfg(target_arch = "aarch64")]
    if super::aarch64::has_neon() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { super::aarch64::cdef::filter::<W, PRI, SEC>(block, pri, sec, out) };
    }
    filter_twin::<W, PRI, SEC>(block, pri, sec, out);
}

/// As [`filter`] for the block of `window`, `height` rows of `W` samples of 8 bits (8 rows, or
/// 4 or 8 of 4), all of the samples around it being in the frame. A step from a sample is
/// [`REACH`] at most, down and across, a primary strength 15 and a secondary one 4.
pub(crate) fn filter_bytes<const W: usize, const PRI: bool, const SEC: bool>(
    window: &Window<u8>,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut [[u8; 8]; 8],
) {
    #[cfg(target_arch = "x86_64")]
    if super::x86::has_sse41() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe {
            super::x86::cdef::filter_bytes::<W, PRI, SEC>(window, height, pri, sec, out)
        };
    }
    #[cfg(target_arch = "aarch64")]
    if super::aarch64::has_neon() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe {
            super::aarch64::cdef::filter_bytes::<W, PRI, SEC>(window, height, pri, sec, out)
        };
    }
    filter_bytes_twin::<W, PRI, SEC>(window, height, pri, sec, out);
}

/// [`filter_bytes`] by [`filter`].
pub(crate) fn filter_bytes_twin<const W: usize, const PRI: bool, const SEC: bool>(
    window: &Window<u8>,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut [[u8; 8]; 8],
) {
    let lines = window.map(|row| row.map(u16::from));
    let block = Block {
        lines: lines.as_flattened(),
        stride: SIDE,
        from: REACH * SIDE + REACH,
        height,
    };
    let mut words = [[0; 8]; 8];
    filter::<W, PRI, SEC>(&block, pri, sec, &mut words);
    *out = words.map(|row| row.map(|v| v as u8));
}

/// Fills the rows `own` from `lines`, where they lie `stride` apart, but for the first two
/// samples of each, which are those it had at `w`. Each is written in one store: the processor
/// takes long to read what lies across two it has just made, as the filter would.
#[inline(always)]
pub(crate) fn carry_bytes(own: &mut [[u8; SIDE]], w: usize, lines: &[u8], stride: usize) {
    #[cfg(target_arch = "x86_64")]
    if super::x86::has_sse41() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { super::x86::cdef::carry(own, w, lines, stride) };
    }
    #[cfg(target_arch = "aarch64")]
    if super::aarch64::has_neon() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { super::aarch64::cdef::carry(own, w, lines, stride) };
    }
    carry_twin(own, w, lines, stride);
}

/// As [`carry_bytes`], for rows of 16-bit samples.
#[inline(always)]
pub(crate) fn carry_words(own: &mut [[u16; SIDE]], w: usize, lines: &[u16], stride: usize) {
    #[cfg(target_arch = "aarch64")]
    if super::aarch64::has_neon() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { super::aarch64::cdef::carry_words(own, w, lines, stride) };
    }
    carry_twin(own, w, lines, stride);
}

/// [`carry_bytes`] in plain Rust, for either kind of sample.
#[inline(always)]
pub(crate) fn carry_twin<T: Copy + Default>(
    own: &mut [[T; SIDE]],
    w: usize,
    lines: &[T],
    stride: usize,
) {
    for (i, to) in own.iter_mut().enumerate() {
        let left = [at(to, w), at(to, w + 1)];
        let row = lines.get(i * stride..).and_then(|row| row.first_chunk());
        let Some(row) = row else {
            return;
        };
        *to = *row;
        let [a, b, ..] = to;
        [*a, *b] = left;
    }
}

/// [`carry_bytes`] of one row, whose first two samples are `left`.
#[cfg(test)]
fn join_bytes(to: &mut [u8; SIDE], left: [u8; 2], row: &[u8; SIDE]) {
    [to[0], to[1]] = left;
    carry_bytes(std::array::from_mut(to), 0, row, SIDE);
}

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
        return unsafe { super::x86::cdef::costs(rows) };
    }
    #[cfg(target_arch = "aarch64")]
    if super::aarch64::has_neon() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { super::aarch64::costs::costs(rows) };
    }
    costs_twin(rows)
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

/// `constrain( diff, threshold, damping )` of the differences of the samples `p` from `x`,
/// added to `sum`. Each step is a loop of its own over the row, which the compiler makes one
/// instruction of.
#[inline(always)]
fn add_constrained<const W: usize>(
    sum: &mut [i16; W],
    p: &[u16; W],
    x: &[u16; W],
    (strength, shift): (u16, u32),
) {
    let mut diff = [0i16; W];
    for (d, (&p, &x)) in diff.iter_mut().zip(p.iter().zip(x)) {
        *d = p.wrapping_sub(x) as i16;
    }
    let size = diff.map(|d| d.max(d.wrapping_neg()));
    let left = size.map(|s| strength.saturating_sub(s as u16 >> (shift & 15)) as i16);
    for (sum, ((&left, &size), &d)) in sum.iter_mut().zip(left.iter().zip(&size).zip(&diff)) {
        let sign = d >> 15;
        *sum += (left.min(size) ^ sign) - sign;
    }
}

/// `constrain( )` of one difference, by [`add_constrained`].
#[cfg(test)]
pub(crate) fn constrained(p: u16, x: u16, strength: u16, shift: u32) -> i16 {
    let mut sum = [0; 8];
    add_constrained(&mut sum, &[p; 8], &[x; 8], (strength, shift));
    assert_eq!(sum, [sum[0]; 8]);
    sum[0]
}

/// [`filter`] in plain Rust.
pub(crate) fn filter_twin<const W: usize, const PRI: bool, const SEC: bool>(
    block: &Block<'_>,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut Rows,
) {
    for (i, out) in out.iter_mut().enumerate().take(block.height) {
        let start = block.from + i * block.stride;
        let row = |step: isize| samples::<W>(block.lines, start.wrapping_add_signed(step));
        let x = row(0);
        let (mut sum, mut max, mut min) = ([0i16; W], x.map(|v| v as i16), *x);
        macro_rules! take {
            ($taps:expr) => {
                for (places, &weight) in $taps.places.iter().zip(&$taps.weights) {
                    let mut part = [0i16; W];
                    for &place in places {
                        for p in [row(place), row(-place)] {
                            add_constrained(&mut part, p, x, ($taps.strength, $taps.shift));
                            if PRI && SEC {
                                max.iter_mut()
                                    .zip(p)
                                    .for_each(|(m, &p)| *m = (*m).max(p as i16));
                                min.iter_mut().zip(p).for_each(|(m, &p)| *m = (*m).min(p));
                            }
                        }
                    }
                    let sums = sum.iter_mut().zip(&part);
                    sums.for_each(|(sum, &part)| *sum += weight * part);
                }
            };
        }
        if PRI {
            take!(pri);
        }
        if SEC {
            take!(sec);
        }
        let Some(out) = out.first_chunk_mut::<W>() else {
            continue;
        };
        let limits = max.iter().zip(&min);
        for ((out, &x), (&sum, (&max, &min))) in out.iter_mut().zip(x).zip(sum.iter().zip(limits)) {
            let filtered = x as i16 + ((8 + sum + (sum >> 15)) >> 4);
            *out = if PRI && SEC {
                filtered.min(max).max(min as i16) as u16
            } else {
                filtered as u16
            };
        }
    }
}

#[cfg(test)]
mod tests;
