//! The deblocking filter's sample filtering process (7.14.6) on eight lines of samples at
//! once, the lines of two edges side by side, each line a 16-bit lane of a register. The
//! values fit as they do in [`crate::deblock::lines::filter`], which holds a line in 16
//! bits as well and is what the twin runs. The compiler turns that code's loops into vector
//! instructions too, but one step at a time through memory, after the lines were put
//! together sample by sample; here the samples go from the plane's rows into registers,
//! turned over there where the lines are rows, the lines stay in registers, and the wide
//! filters' sums are carried from one sample to the next. NEON and SSE4.1 (its SSE2 part).
//!
//! Both architectures run the same steps, written once in [`kernel`] over a register type
//! `V` and a handful of operations that each architecture's file defines.

use super::{Kind, Level};
use crate::deblock::Strength;
use crate::deblock::lines::{self, Lanes, Lines};

/// Eight lines of samples across an edge, where a plane holds them.
#[derive(Debug)]
pub(crate) struct Eight<'a> {
    /// The plane's samples from the first the lines hold, a row every `stride`. Where the
    /// lines are rows, eight rows from [`Eight::before`] samples before the edge to as many
    /// past it; where they are columns, rows of eight samples from as many rows above the
    /// edge as the filter reaches ([`reach`]) to as many below.
    pub(crate) block: &'a mut [u16],
    /// How far apart rows start.
    pub(crate) stride: usize,
    /// Whether the edge is vertical: the lines are then rows, else columns.
    pub(crate) vertical: bool,
    /// `filterSize`: 4, 8 or 16.
    pub(crate) size: usize,
    /// Whether the plane is a chroma plane.
    pub(crate) chroma: bool,
}

impl Eight<'_> {
    /// How many samples before a vertical edge of `size` its rows are taken from: 4, or 8
    /// for the widest filter, a register or two a row whatever the filter reads.
    pub(crate) fn before(size: usize) -> usize {
        if size == 16 { 8 } else { 4 }
    }
}

/// Whether the block of `e` holds its lines: every row of it, at a size the filter has.
fn holds(e: &Eight<'_>) -> bool {
    let (width, rows) = if e.vertical {
        (2 * Eight::before(e.size), 8)
    } else {
        (8, 2 * reach(e.size, e.chroma))
    };
    matches!(e.size, 4 | 8 | 16)
        && e.stride >= width
        && e.block.len() >= (rows - 1) * e.stride + width
}

/// How many samples each side of an edge filtered at `size` the filter reads.
pub(crate) fn reach(size: usize, chroma: bool) -> usize {
    match size {
        4 => 2,
        8 if chroma => 3,
        8 => 4,
        _ => 7,
    }
}

/// The sample filtering process on the eight lines `e`, of samples of `depth` bits (8 or
/// 10), with the instructions of `at`, which the processor must have. Does nothing and
/// gives false if the block doesn't hold the lines or the size is none of the filter's.
#[inline]
pub(crate) fn filter(at: Level, e: &mut Eight<'_>, st: Strength, depth: u8) -> bool {
    let shift = u32::from(depth.saturating_sub(8));
    let limits = [st.limit, st.blimit, st.thresh].map(|v| (v << shift) as i16);
    if !holds(e) {
        return false;
    }
    let fits = depth == 8 || depth == 10;
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        Kind::Neon if fits => super::aarch64::deblock_eight(e, limits, depth),
        #[cfg(target_arch = "x86_64")]
        Kind::Sse41 if fits => super::x86::deblock_eight(e, limits, depth),
        _ => filter_twin(e, st, depth),
    }
}

/// Where the samples of the lines' tap `k` (`p6` at 0 to `q6` at 13) start in the block
/// of `e` and how far apart the lines' samples lie there; none for a tap the filter doesn't
/// read.
fn place(e: &Eight<'_>, k: usize) -> Option<(usize, usize)> {
    let reach = reach(e.size, e.chroma);
    let k = (k + reach).checked_sub(7).filter(|&k| k < 2 * reach)?;
    Some(if e.vertical {
        (Eight::before(e.size) - reach + k, e.stride)
    } else {
        (k * e.stride, 1)
    })
}

/// [`filter`] in plain Rust: its twin.
pub(crate) fn filter_twin(e: &mut Eight<'_>, st: Strength, depth: u8) -> bool {
    if !holds(e) {
        return false;
    }
    let mut s: Lines<8> = [Lanes([0; 8]); 14];
    for (k, tap) in s.iter_mut().enumerate() {
        let Some((first, apart)) = place(e, k) else {
            continue;
        };
        for (line, lane) in tap.0.iter_mut().enumerate() {
            let Some(&v) = e.block.get(first + line * apart) else {
                return false;
            };
            *lane = v as i16;
        }
    }
    let changed = lines::filter(&mut s, e.size, e.chroma, st, depth).unsigned_abs();
    for (k, tap) in s.iter().enumerate().skip(7 - changed).take(2 * changed) {
        let Some((first, apart)) = place(e, k) else {
            continue;
        };
        for (line, &lane) in tap.0.iter().enumerate() {
            if let Some(v) = e.block.get_mut(first + line * apart) {
                *v = lane as u16;
            }
        }
    }
    true
}

/// The functions of [`filter`] for one architecture, compiled for `$feature`. The file
/// that calls this defines the register type `V` of eight 16-bit lanes and, each compiled
/// for the same instructions: `splat` (a value in every lane), `load` and `store` (the
/// lanes from and to eight samples), `add`, `sub`, `min`, `max`, `and`, `or`, `not`,
/// `apart` (the absolute difference), `above` (all ones in the lanes where the first is
/// the greater), `pick` (the second where the first is all ones, else the third), `shr`
/// (an arithmetic shift right), `any` (whether any lane is set), and `zip16`, `zip32` and
/// `zip64` (two registers' lanes of that many bits in turn: the lower halves', then the
/// upper halves').
macro_rules! kernel {
    ($feature:literal) => {
        /// [`crate::simd::deblock::filter`] for samples of 8 or 10 bits, with the limit,
        /// the edge limit and the threshold of high edge variance shifted for the depth.
        #[target_feature(enable = $feature)]
        fn deblock_eight_inner(
            e: &mut crate::simd::deblock::Eight<'_>,
            limits: [i16; 3],
            depth: u8,
        ) -> bool {
            if e.vertical {
                deblock_rows(e, limits, depth)
            } else {
                deblock_columns(e, limits, depth)
            }
        }

        /// The eight lines of a horizontal edge: each row of the block holds the eight
        /// lines' samples one step from the edge.
        #[inline]
        #[target_feature(enable = $feature)]
        fn deblock_columns(
            e: &mut crate::simd::deblock::Eight<'_>,
            limits: [i16; 3],
            depth: u8,
        ) -> bool {
            let reach = crate::simd::deblock::reach(e.size, e.chroma);
            let first = 7 - reach;
            let mut v = [splat(0); 14];
            let rows = e.block.chunks(e.stride.max(1));
            let mut held = 0;
            for (v, row) in v.iter_mut().skip(first).zip(rows).take(2 * reach) {
                let Some(row) = row.first_chunk() else {
                    return false;
                };
                *v = load(row);
                held += 1;
            }
            if held < 2 * reach {
                return false;
            }
            let changed = deblock_lines(&mut v, (e.size, e.chroma), limits, depth);
            let rows = e.block.chunks_mut(e.stride.max(1));
            let new = v.iter().skip(first).zip(rows);
            for (v, row) in new.skip(reach - changed).take(2 * changed) {
                if let Some(row) = row.first_chunk_mut() {
                    store(*v, row);
                }
            }
            true
        }

        /// The eight lines of a vertical edge: each row of the block is a line, of 8
        /// samples about the edge or 16 for the widest filter, turned over into registers
        /// of one step from the edge each, and turned back.
        #[inline]
        #[target_feature(enable = $feature)]
        fn deblock_rows(
            e: &mut crate::simd::deblock::Eight<'_>,
            limits: [i16; 3],
            depth: u8,
        ) -> bool {
            let wide = e.size == 16;
            let zero = splat(0);
            let (mut left, mut right) = ([zero; 8], [zero; 8]);
            let rows = e.block.chunks(e.stride.max(1));
            let mut held = 0;
            for ((left, right), row) in left.iter_mut().zip(&mut right).zip(rows) {
                let Some((first, rest)) = row.split_first_chunk() else {
                    return false;
                };
                *left = load(first);
                if wide {
                    let Some(second) = rest.first_chunk() else {
                        return false;
                    };
                    *right = load(second);
                }
                held += 1;
            }
            if held < 8 {
                return false;
            }
            let l = transpose(left);
            let r = if wide { transpose(right) } else { right };
            let mut v = if wide {
                [
                    l[1], l[2], l[3], l[4], l[5], l[6], l[7], r[0], r[1], r[2], r[3], r[4], r[5],
                    r[6],
                ]
            } else {
                [
                    zero, zero, zero, l[0], l[1], l[2], l[3], l[4], l[5], l[6], l[7], zero, zero,
                    zero,
                ]
            };
            let changed = deblock_lines(&mut v, (e.size, e.chroma), limits, depth);
            if changed == 0 {
                return true;
            }
            let (left, right) = if wide {
                (
                    transpose([l[0], v[0], v[1], v[2], v[3], v[4], v[5], v[6]]),
                    transpose([v[7], v[8], v[9], v[10], v[11], v[12], v[13], r[7]]),
                )
            } else {
                (
                    transpose([v[3], v[4], v[5], v[6], v[7], v[8], v[9], v[10]]),
                    r,
                )
            };
            let rows = e.block.chunks_mut(e.stride.max(1));
            for ((left, right), row) in left.iter().zip(&right).zip(rows) {
                let Some((first, rest)) = row.split_first_chunk_mut() else {
                    continue;
                };
                store(*left, first);
                if let (true, Some(second)) = (wide, rest.first_chunk_mut()) {
                    store(*right, second);
                }
            }
            true
        }

        /// Eight rows of eight values as eight columns, and back.
        #[inline]
        #[target_feature(enable = $feature)]
        fn transpose([r0, r1, r2, r3, r4, r5, r6, r7]: [V; 8]) -> [V; 8] {
            let ((a0, a1), (a2, a3)) = (zip16(r0, r1), zip16(r2, r3));
            let ((a4, a5), (a6, a7)) = (zip16(r4, r5), zip16(r6, r7));
            let ((b0, b1), (b2, b3)) = (zip32(a0, a2), zip32(a1, a3));
            let ((b4, b5), (b6, b7)) = (zip32(a4, a6), zip32(a5, a7));
            let ((c0, c1), (c2, c3)) = (zip64(b0, b4), zip64(b1, b5));
            let ((c4, c5), (c6, c7)) = (zip64(b2, b6), zip64(b3, b7));
            [c0, c1, c2, c3, c4, c5, c6, c7]
        }

        /// The sample filtering process on the lines `v`, `p6` to `q6`, in place. Gives
        /// how many samples each side of the edge may have changed.
        #[inline]
        #[target_feature(enable = $feature)]
        fn deblock_lines(
            v: &mut [V; 14],
            (size, chroma): (usize, bool),
            [limit, blimit, thresh]: [i16; 3],
            depth: u8,
        ) -> usize {
            let [p6, p5, p4, p3, p2, p1, p0, q0, q1, q2, q3, q4, q5, q6] = *v;
            let (limit, blimit, thresh) = (splat(limit), splat(blimit), splat(thresh));
            // The filter mask process (7.14.6.2).
            let (p10, q10) = (apart(p1, p0), apart(q1, q0));
            let hev = or(above(p10, thresh), above(q10, thresh));
            let step = apart(p0, q0);
            let across = add(add(step, step), shr::<1>(apart(p1, q1)));
            let mut mask = or(
                or(above(p10, limit), above(q10, limit)),
                above(across, blimit),
            );
            if size > 4 {
                mask = or(mask, above(apart(p2, p1), limit));
                mask = or(mask, above(apart(q2, q1), limit));
            }
            if size > 4 && !chroma {
                mask = or(mask, above(apart(p3, p2), limit));
                mask = or(mask, above(apart(q3, q2), limit));
            }
            let filter = not(mask);
            if !any(filter) {
                return 0;
            }
            let one = splat(1 << (depth - 8));
            let mut flat = splat(0);
            if size >= 8 {
                let mut over = or(above(p10, one), above(q10, one));
                over = or(
                    over,
                    or(above(apart(p2, p0), one), above(apart(q2, q0), one)),
                );
                if !chroma {
                    over = or(
                        over,
                        or(above(apart(p3, p0), one), above(apart(q3, q0), one)),
                    );
                }
                flat = and(filter, not(over));
            }
            let mut widest = splat(0);
            if size >= 16 {
                let mut over = or(above(apart(p4, p0), one), above(apart(q4, q0), one));
                over = or(
                    over,
                    or(above(apart(p5, p0), one), above(apart(q5, q0), one)),
                );
                over = or(
                    over,
                    or(above(apart(p6, p0), one), above(apart(q6, q0), one)),
                );
                widest = and(flat, not(over));
            }
            let wider = and(flat, not(widest));
            let narrowly = and(filter, not(flat));
            // Each filter's samples are made from the lines as they came, then put into
            // the lines that take that filter.
            let n = if chroma { 2 } else { 3 };
            let narrow = any(narrowly).then(|| deblock_narrow([p1, p0, q0, q1], hev, depth));
            let wide = any(wider).then(|| deblock_wide(v, n, isize::from(chroma), 3));
            let sixteen = any(widest).then(|| deblock_wide(v, 6, 1, 4));
            let mut reach = 0;
            if let Some(new) = narrow {
                for (old, new) in v.iter_mut().skip(5).zip(new) {
                    *old = pick(narrowly, new, *old);
                }
                reach = 2;
            }
            if let Some(new) = wide {
                let taps = v.iter_mut().skip(7 - n as usize).zip(new);
                for (old, new) in taps.take(2 * n as usize) {
                    *old = pick(wider, new, *old);
                }
                reach = reach.max(n as usize);
            }
            if let Some(new) = sixteen {
                for (old, new) in v.iter_mut().skip(1).zip(new) {
                    *old = pick(widest, new, *old);
                }
                reach = 6;
            }
            reach
        }

        /// The narrow filter process (7.14.6.3) on `p1`, `p0`, `q0` and `q1`: the new ones.
        #[inline]
        #[target_feature(enable = $feature)]
        fn deblock_narrow([p1, p0, q0, q1]: [V; 4], hev: V, depth: u8) -> [V; 4] {
            let half = splat(0x80 << (depth - 8));
            let (lo, hi) = (splat(-(1 << (depth - 1))), splat((1 << (depth - 1)) - 1));
            let (ps1, ps0) = (sub(p1, half), sub(p0, half));
            let (qs0, qs1) = (sub(q0, half), sub(q1, half));
            let filter = and(max(min(sub(ps1, qs1), hi), lo), hev);
            let step = sub(qs0, ps0);
            let filter = max(min(add(filter, add(step, add(step, step))), hi), lo);
            let filter1 = shr::<3>(min(add(filter, splat(4)), hi));
            let filter2 = shr::<3>(min(add(filter, splat(3)), hi));
            let new_p0 = add(max(min(add(ps0, filter2), hi), lo), half);
            let new_q0 = add(max(min(sub(qs0, filter1), hi), lo), half);
            // Without high edge variance the outer samples move by half as much.
            let f = shr::<1>(add(filter1, splat(1)));
            let new_p1 = add(max(min(add(ps1, f), hi), lo), half);
            let new_q1 = add(max(min(sub(qs1, f), hi), lo), half);
            [pick(hev, p1, new_p1), new_p0, new_q0, pick(hev, q1, new_q1)]
        }

        /// The wide filter process (7.14.6.4) with `n` taps each side, `n2` of them
        /// doubled, and `log2_size` (3 or 4): the new samples from `-n` to `n - 1`, each
        /// sum made from the one before by the samples that enter and leave it.
        #[inline]
        #[target_feature(enable = $feature)]
        fn deblock_wide(v: &[V; 14], n: isize, n2: isize, log2_size: u32) -> [V; 12] {
            let zero = splat(0);
            let tap = |k: isize| {
                let k = k.clamp(-(n + 1), n) + 7;
                v.get(k as usize).copied().unwrap_or(zero)
            };
            let mut sum = splat(1 << (log2_size - 1));
            for j in -n..=n {
                sum = add(sum, tap(j - n));
            }
            for j in -n2..=n2 {
                sum = add(sum, tap(j - n));
            }
            let mut out = [zero; 12];
            for (i, out) in (-n..n).zip(out.iter_mut()) {
                if i > -n {
                    sum = sub(add(sum, tap(i + n)), tap(i - 1 - n));
                    sum = sub(add(sum, tap(i + n2)), tap(i - 1 - n2));
                }
                *out = if log2_size == 3 {
                    shr::<3>(sum)
                } else {
                    shr::<4>(sum)
                };
            }
            out
        }
    };
}
pub(super) use kernel;

#[cfg(test)]
mod tests;
