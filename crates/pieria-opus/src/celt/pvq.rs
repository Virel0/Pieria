//! The shape of a band: a pyramid vector quantizer codeword of `k` pulses in `n` dimensions
//! (RFC 6716, 4.3.4.2), turned into a unit vector and spread by rotations (4.3.4.3).

use crate::range::RangeDecoder;
use crate::simd::madd;

/// The most dimensions a codeword has: the widest band at the longest transform.
const MAX_N: usize = 176;
/// The most pulses a codeword has: 40 pseudo-pulses.
const MAX_K: usize = 128;

/// Zeros before each row of [`codebook_sizes`], so the walk can read four entries below any
/// `k` without a check.
const PAD: usize = 4;
/// The length of a row of [`codebook_sizes`].
const ROW: usize = PAD + MAX_K + 1;

/// V(n, k), the number of codewords of `k` pulses in `n` dimensions, for every `n` and `k` a
/// band can have, in rows of [`ROW`] by `n`, `k` from [`PAD`] on: V(0, 0) = 1, V(0, k) = 0,
/// V(n, 0) = 1 and V(n, k) = V(n-1, k) + V(n, k-1) + V(n-1, k-1) (4.3.4.2). Codebooks a frame
/// can code have fewer than 2^32 codewords; larger ones are held as `u32::MAX`, which no
/// codebook reaches. Built once, the first time a decoder needs it.
fn codebook_sizes() -> &'static [u32] {
    static TABLE: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = vec![0u32; (MAX_N + 1) * ROW];
        let mut prev = vec![0u32; MAX_K + 1];
        if let Some(v) = prev.first_mut() {
            *v = 1;
        }
        for (i, row) in table.as_chunks_mut::<ROW>().0.iter_mut().enumerate() {
            let cur = row.get_mut(PAD..).unwrap_or_default();
            if i > 0 {
                let mut left = 0u32;
                for (j, (c, &up)) in cur.iter_mut().zip(prev.iter()).enumerate() {
                    let diag = if j == 0 {
                        0
                    } else {
                        prev.get(j - 1).copied().unwrap_or(0)
                    };
                    *c = if j == 0 {
                        1
                    } else {
                        up.saturating_add(left).saturating_add(diag)
                    };
                    left = *c;
                }
            } else {
                cur.copy_from_slice(&prev);
            }
            prev.copy_from_slice(cur);
        }
        table
    })
}

/// V(n, k) for every `k` up to [`MAX_K`], as [`codebook_sizes`] holds them; empty past
/// [`MAX_N`].
#[allow(
    dead_code,
    reason = "the CELT frame encoder, which uses it, comes in a following change"
)]
pub(super) fn sizes(n: usize) -> &'static [u32] {
    codebook_sizes()
        .get(n * ROW + PAD..(n + 1) * ROW)
        .unwrap_or_default()
}

/// V(n, k), saturated at `u32::MAX` as [`codebook_sizes`] holds it.
pub(super) fn v(n: usize, k: usize) -> u32 {
    if n > MAX_N || k > MAX_K {
        return u32::MAX;
    }
    codebook_sizes()
        .get(n * ROW + PAD + k)
        .copied()
        .unwrap_or(u32::MAX)
}

/// For each `rest` below [`MAX_N`] and `k` up to [`MAX_K`], in rows of `MAX_K + 1`: the
/// codewords whose next dimension is positive or zero, U(rest + 1, k + 1) = (V(rest, k) +
/// V(rest + 1, k)) / 2, and where the walk for its magnitude starts, that less V(rest, k).
/// Built once, from [`codebook_sizes`]; entries past the codebooks a frame can code are
/// meaningless but never read.
fn sign_bounds() -> &'static [(u32, u32)] {
    static TABLE: std::sync::OnceLock<Vec<(u32, u32)>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let v = codebook_sizes();
        let at = |n: usize, k: usize| u64::from(v.get(n * ROW + PAD + k).copied().unwrap_or(0));
        (0..MAX_N)
            .flat_map(|rest| (0..=MAX_K).map(move |k| (rest, k)))
            .map(|(rest, k)| {
                let u = ((at(rest, k) + at(rest + 1, k)) >> 1) as u32;
                (u, u.wrapping_sub(at(rest, k) as u32))
            })
            .collect()
    })
}

/// Decodes a codeword of `k` pulses in `y.len()` dimensions into `y` (4.3.4.2). Gives false if
/// the codebook is too large to code, which the allocation never asks for; `y` is then left at
/// zero.
pub(super) fn decode_pulses(rd: &mut RangeDecoder<'_>, y: &mut [i32], k: usize) -> bool {
    let total = v(y.len(), k);
    if total < 2 || total == u32::MAX {
        y.fill(0);
        return false;
    }
    pulses(y, k, rd.uint(total));
    true
}

/// Codeword `i` of `k` pulses in `y.len()` dimensions, into `y`; `i` is below V(n, k), which
/// is below 2^32.
///
/// Each dimension takes its sign from where the index falls against U(rest + 1, k + 1), the
/// codewords whose dimension is positive or zero, and its magnitude by walking down
/// V(rest, k) from the pulses left, `rest` being the dimensions after it. Once one pulse or
/// none is left, or two dimensions, what remains has a closed form: the walk would take a step
/// per dimension or per pulse there.
pub(crate) fn pulses(y: &mut [i32], k: usize, mut i: u32) {
    let n = y.len();
    // Every V below is at most V(n, k), so none is saturated.
    let table = codebook_sizes();
    let bounds = sign_bounds();
    let mut k = k;
    let mut j = 0;
    while j + 2 < n && k > 1 {
        let Some(out) = y.get_mut(j) else {
            break;
        };
        let rest = n - j - 1;
        let at = rest * ROW + PAD;
        let (p, start) = bounds
            .get(rest * (MAX_K + 1) + k)
            .copied()
            .unwrap_or((0, 0));
        let negative = i >= p;
        if negative {
            i -= p;
        }
        let k0 = k;
        // The walk down V(rest, k - 1), V(rest, k - 2), ... takes a step while the bound,
        // starting at p - V(rest, k) and less each value in turn, is above the index: while
        // `gap`, the bound less the index, is above the sum of the values passed. Four steps at
        // a time without a branch each, from the four values below k: the sums only grow, so
        // the steps taken are the sums below the gap. A valid index ends the walk by k = 0, so
        // the zeros before the row change nothing.
        let mut gap = i64::from(start) - i64::from(i);
        while let Some(&[v4, v3, v2, v1, _]) = table
            .get(at + k - PAD..=at + k)
            .and_then(|w| <&[u32; 5]>::try_from(w).ok())
        {
            let (v1, v2, v3, v4) = (i64::from(v1), i64::from(v2), i64::from(v3), i64::from(v4));
            let (s1, s2) = (v1, v1 + v2);
            let s3 = s2 + v3;
            let taken = [(0, v1), (s1, v2), (s2, v3), (s3, v4)].map(|(sum, v)| (gap > sum, v));
            let steps = taken.iter().filter(|(more, _)| *more).count();
            gap -= taken
                .iter()
                .map(|&(more, v)| if more { v } else { 0 })
                .sum::<i64>();
            k = k.saturating_sub(steps);
            if steps < 4 {
                break;
            }
        }
        let mag = (k0 - k) as i32;
        *out = if negative { -mag } else { mag };
        // The index left: what the steps passed, less the gap.
        i = u32::try_from(-gap).unwrap_or(0);
        j += 1;
    }
    let rest = y.get_mut(j..).unwrap_or_default();
    match k {
        0 => rest.fill(0),
        1 => one_pulse(rest, i),
        _ => last_two(rest, k, i),
    }
}

/// The rest of a codeword with one pulse left, from index `i`: at each dimension, index 0 is
/// the pulse there, positive, and the last index, 2 d - 1 for `d` dimensions left, the pulse
/// there, negative (V(d, 1) = 2 d); the others go on to the next dimension, one less. So the
/// pulse is positive at `i` below `d`, and negative at `2 d - 1 - i` from there.
fn one_pulse(y: &mut [i32], i: u32) {
    let d = y.len();
    y.fill(0);
    let i = i as usize;
    let (at, pulse) = if i < d {
        (i, 1)
    } else {
        ((2 * d).saturating_sub(1 + i), -1)
    };
    if let Some(v) = y.get_mut(at) {
        *v = pulse;
    }
}

/// [`pulses`]' plain twin: codeword `i` of `k` pulses in `y.len()` dimensions, walking down
/// V(rest, k) one step per pulse in every dimension, as 4.3.4.2 describes it.
pub(crate) fn pulses_plainly(y: &mut [i32], k: usize, mut i: u32) {
    let n = y.len();
    let mut k = k;
    for (j, out) in y.iter_mut().enumerate() {
        let rest = n - j - 1;
        let here = v(rest, k);
        let mut p = ((u64::from(here) + u64::from(v(rest + 1, k))) >> 1) as u32;
        let negative = i >= p;
        if negative {
            i -= p;
        }
        let k0 = k;
        p = p.wrapping_sub(here);
        while p > i && k > 0 {
            k -= 1;
            p = p.wrapping_sub(v(rest, k));
        }
        let mag = (k0 - k) as i32;
        *out = if negative { -mag } else { mag };
        i = i.wrapping_sub(p);
    }
}

/// The number of codewords of `k` pulses in `n` dimensions, if a frame can code that many.
pub(crate) fn codewords(n: usize, k: usize) -> Option<u32> {
    let total = v(n, k);
    (total != u32::MAX).then_some(total)
}

/// The last one or two dimensions of a codeword of `k` pulses from index `i` (`cwrsi2`,
/// `cwrsi1`): with two left, U(2, k) = 2k - 1 for k > 0, so the sign falls at 2k + 1 and the
/// pulses left for the last dimension are half the index left, rounded up.
fn last_two(y: &mut [i32], k: usize, mut i: u32) {
    let k = k as u32;
    let (rest, last) = match y {
        [a, b] => {
            let negative = i > 2 * k;
            if negative {
                i -= 2 * k + 1;
            }
            let left = (i + 1) >> 1;
            if left > 0 {
                i -= 2 * left - 1;
            }
            let mag = (k - left) as i32;
            *a = if negative { -mag } else { mag };
            (left, b)
        }
        [b] => (k, b),
        _ => return,
    };
    *last = if i > 0 { -(rest as i32) } else { rest as i32 };
}

/// Decodes a band's shape of `k` pulses into `x`, scaled to `gain`, spread as `spread` says
/// over `b` blocks, and gives which blocks got pulses (`alg_unquant`).
pub(super) fn unquant(
    rd: &mut RangeDecoder<'_>,
    x: &mut [f32],
    k: usize,
    spread: u32,
    b: usize,
    gain: f32,
    scratch: &mut Scratch,
) -> u32 {
    let n = x.len();
    let fused = scratch.fused;
    let Some(iy) = scratch.pulses.get_mut(..n) else {
        // No band is this wide: as a codebook too large to code, a shape of zeros.
        x.fill(0.0);
        return collapse_mask(&[], b);
    };
    decode_pulses(rd, iy, k);
    // A sum of squared pulses is an integer below 2^24 (at most 128 pulses), so summing in
    // integers gives exactly the float sum, in any order.
    let ryy = iy.iter().map(|&v| v * v).sum::<i32>() as f32;
    let g = if ryy > 0.0 {
        (1.0 / ryy.sqrt()) * gain
    } else {
        0.0
    };
    for (x, &y) in x.iter_mut().zip(iy.iter()) {
        *x = g * y as f32;
    }
    if fused {
        crate::simd::spread(x, -1, b, k, spread);
    } else {
        rotate(x, -1, b, k, spread);
    }
    collapse_mask(iy, b)
}

/// Which of `b` blocks of `iy` hold a pulse, a bit each.
fn collapse_mask(iy: &[i32], b: usize) -> u32 {
    if b <= 1 {
        return 1;
    }
    let n0 = iy.len() / b;
    let mut mask = 0;
    for (block, chunk) in iy.chunks(n0.max(1)).take(b).enumerate() {
        if chunk.iter().any(|&v| v != 0) {
            mask |= 1 << block;
        }
    }
    mask
}

/// Buffers [`unquant`] reuses.
#[derive(Debug, Clone)]
pub(super) struct Scratch {
    /// A codeword's pulses, as many as the widest band has dimensions.
    pulses: [i32; MAX_N],
    /// Whether the decoder runs the fused code where the processor has it (`crate::simd`):
    /// true but in the twins' comparisons.
    pub fused: bool,
}

impl Default for Scratch {
    fn default() -> Self {
        Self {
            pulses: [0; MAX_N],
            fused: true,
        }
    }
}

/// Scales `x` to the norm `gain` (`renormalise_vector`).
pub(super) fn renormalise(x: &mut [f32], gain: f32) {
    let e: f32 = 1e-15 + x.iter().map(|v| v * v).sum::<f32>();
    let g = (1.0 / e.sqrt()) * gain;
    x.iter_mut().for_each(|v| *v *= g);
}

/// One pass of rotations of pairs `stride` apart, forwards then backwards (`exp_rotation1`).
/// Each pair takes the sample its neighbour `stride` below just rotated, so with a stride of 1
/// the pass runs along the samples carrying the one just rotated; with more, it runs a block
/// of `stride` pairs at a time, whose pairs are independent, in the order the reference runs
/// them otherwise.
#[inline(always)]
fn rotate_pairs<const FMA: bool>(x: &mut [f32], stride: usize, c: f32, s: f32) {
    let len = x.len();
    if stride == 0 || len <= stride {
        return;
    }
    let pair = |p: &mut f32, q: &mut f32| {
        let (x1, x2) = (*p, *q);
        *q = madd::<FMA>(c, x2, s * x1);
        *p = madd::<FMA>(c, x1, -(s * x2));
    };
    if stride == 1 {
        let mut slots = x.iter_mut();
        if let Some(mut prev) = slots.next() {
            let mut carry = *prev;
            for slot in slots {
                let x2 = *slot;
                *prev = madd::<FMA>(c, carry, -(s * x2));
                carry = madd::<FMA>(s, carry, c * x2);
                prev = slot;
            }
            *prev = carry;
        }
        let mut slots = x.get_mut(..len - 1).unwrap_or_default().iter_mut().rev();
        if let Some(mut top) = slots.next() {
            let mut carry = *top;
            for slot in slots {
                let x1 = *slot;
                *top = madd::<FMA>(c, carry, s * x1);
                carry = madd::<FMA>(-s, carry, c * x1);
                top = slot;
            }
            *top = carry;
        }
        return;
    }
    let mut at = 0;
    while at + stride < len {
        let (head, tail) = x.split_at_mut(at + stride);
        let firsts = head.get_mut(at..).unwrap_or_default();
        firsts
            .iter_mut()
            .zip(tail.iter_mut())
            .for_each(|(p, q)| pair(p, q));
        at += stride;
    }
    let mut hi = len.saturating_sub(2 * stride);
    while hi > 0 {
        let lo = hi.saturating_sub(stride);
        let (head, tail) = x.split_at_mut(lo + stride);
        let firsts = head.get_mut(lo..hi).unwrap_or_default();
        firsts
            .iter_mut()
            .zip(tail.iter_mut())
            .for_each(|(p, q)| pair(p, q));
        hi = lo;
    }
}

/// Spreads (`dir` 1) or unspreads (`dir` -1) a shape of `k` pulses over `blocks` blocks
/// (`exp_rotation`, 4.3.4.3).
pub(crate) fn rotate(x: &mut [f32], dir: i32, blocks: usize, k: usize, spread: u32) {
    rotate_with::<false>(x, dir, blocks, k, spread);
}

/// [`rotate`], fused with `FMA` (`crate::simd`), inlined into its caller, so that a caller
/// compiled for FMA compiles it for FMA too.
#[inline(always)]
pub(crate) fn rotate_with<const FMA: bool>(
    x: &mut [f32],
    dir: i32,
    blocks: usize,
    k: usize,
    spread: u32,
) {
    const FACTOR: [usize; 3] = [15, 10, 5];
    let len = x.len();
    if 2 * k >= len || spread == 0 {
        return;
    }
    let factor = FACTOR.get(spread as usize - 1).copied().unwrap_or(5);
    let gain = len as f32 / (len + factor * k) as f32;
    let theta = 0.5 * (gain * gain);
    let c = (0.5 * std::f32::consts::PI * theta).cos();
    let s = (0.5 * std::f32::consts::PI * (1.0 - theta)).cos();
    let mut stride2 = 0;
    if len >= 8 * blocks {
        stride2 = 1;
        while (stride2 * stride2 + stride2) * blocks + (blocks >> 2) < len {
            stride2 += 1;
        }
    }
    let sub = len / blocks.max(1);
    for chunk in x.chunks_mut(sub.max(1)).take(blocks) {
        if dir < 0 {
            if stride2 != 0 {
                rotate_pairs::<FMA>(chunk, stride2, s, c);
            }
            rotate_pairs::<FMA>(chunk, 1, c, s);
        } else {
            rotate_pairs::<FMA>(chunk, 1, c, -s);
            if stride2 != 0 {
                rotate_pairs::<FMA>(chunk, stride2, s, -c);
            }
        }
    }
}

#[cfg(test)]
mod tests;
