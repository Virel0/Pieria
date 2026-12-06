//! The shape of a band: a pyramid vector quantizer codeword of `k` pulses in `n` dimensions
//! (RFC 6716, 4.3.4.2), turned into a unit vector and spread by rotations (4.3.4.3).

use crate::range::RangeDecoder;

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

/// V(n, k), saturated at `u32::MAX` as [`codebook_sizes`] holds it.
fn v(n: usize, k: usize) -> u32 {
    if n > MAX_N || k > MAX_K {
        return u32::MAX;
    }
    codebook_sizes()
        .get(n * ROW + PAD + k)
        .copied()
        .unwrap_or(u32::MAX)
}

/// Decodes a codeword of `k` pulses in `y.len()` dimensions into `y` (4.3.4.2). Gives false if
/// the codebook is too large to code, which the allocation never asks for; `y` is then left at
/// zero.
///
/// Each dimension but the last two takes its sign from where the index falls against
/// U(rest + 1, k + 1), the codewords whose dimension is positive or zero, and its magnitude
/// by walking down V(rest, k) from the pulses left, `rest` being the dimensions after it. The
/// last two dimensions have closed forms, as the reference's `cwrsi2` and `cwrsi1` decode
/// them: the walk would take one step per pulse there.
pub(super) fn decode_pulses(rd: &mut RangeDecoder<'_>, y: &mut [i32], k: usize) -> bool {
    let n = y.len();
    let total = v(n, k);
    if total < 2 || total == u32::MAX {
        y.fill(0);
        return false;
    }
    // Every V below is at most V(n, k), so none is saturated.
    let table = codebook_sizes();
    let mut i = rd.uint(total);
    let mut k = k;
    let (head, tail) = y.split_at_mut(n.saturating_sub(2));
    for (j, out) in head.iter_mut().enumerate() {
        let rest = n - j - 1;
        let at = rest * ROW + PAD;
        // V(rest + 1, k) and V(rest, k): the codewords with this dimension positive or zero
        // number half their sum.
        let up = table.get(at + ROW + k).copied().unwrap_or(0);
        let here = table.get(at + k).copied().unwrap_or(0);
        let mut p = ((u64::from(here) + u64::from(up)) >> 1) as u32;
        let negative = i >= p;
        if negative {
            i -= p;
        }
        let k0 = k;
        p -= here;
        // The walk four steps at a time, without a branch each: the bounds fall while they are
        // above the index, and once one isn't, those after aren't either (they only fall, and
        // saturate at 0), so the steps taken are the bounds above it. A valid index ends the
        // walk by k = 0, so the zeros before the row change nothing.
        while let Some(&[v4, v3, v2, v1, _]) = table
            .get(at + k - PAD..=at + k)
            .and_then(|w| <&[u32; 5]>::try_from(w).ok())
        {
            let q1 = p.saturating_sub(v1);
            let q2 = q1.saturating_sub(v2);
            let q3 = q2.saturating_sub(v3);
            let q4 = q3.saturating_sub(v4);
            let mut steps = 0;
            let mut next = p;
            for (from, to) in [(p, q1), (q1, q2), (q2, q3), (q3, q4)] {
                let more = from > i;
                steps += usize::from(more);
                next = if more { to } else { next };
            }
            p = next;
            k = k.saturating_sub(steps);
            if steps < 4 {
                break;
            }
        }
        let mag = (k0 - k) as i32;
        *out = if negative { -mag } else { mag };
        i -= p;
    }
    last_two(tail, k, i);
    true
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
    let iy = &mut scratch.pulses;
    iy.clear();
    iy.resize(n, 0);
    decode_pulses(rd, iy, k);
    let ryy: f32 = iy.iter().map(|&v| (v * v) as f32).sum();
    let g = if ryy > 0.0 {
        (1.0 / ryy.sqrt()) * gain
    } else {
        0.0
    };
    for (x, &y) in x.iter_mut().zip(iy.iter()) {
        *x = g * y as f32;
    }
    rotate(x, -1, b, k, spread);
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
#[derive(Debug, Clone, Default)]
pub(super) struct Scratch {
    pulses: Vec<i32>,
}

/// Scales `x` to the norm `gain` (`renormalise_vector`).
pub(super) fn renormalise(x: &mut [f32], gain: f32) {
    let e: f32 = 1e-15 + x.iter().map(|v| v * v).sum::<f32>();
    let g = (1.0 / e.sqrt()) * gain;
    x.iter_mut().for_each(|v| *v *= g);
}

/// One pass of rotations of pairs `stride` apart, forwards then backwards (`exp_rotation1`).
/// Each pass runs along the chains of samples `stride` apart, carrying the sample just rotated
/// into the next pair.
fn rotate_pairs(x: &mut [f32], stride: usize, c: f32, s: f32) {
    let len = x.len();
    if stride == 0 || len <= stride {
        return;
    }
    for r in 0..stride {
        let mut chain = x.iter_mut().skip(r).step_by(stride);
        let Some(mut prev) = chain.next() else {
            continue;
        };
        let mut carry = *prev;
        for slot in chain {
            let x2 = *slot;
            *prev = c * carry - s * x2;
            carry = c * x2 + s * carry;
            prev = slot;
        }
        *prev = carry;
    }
    for r in 0..stride {
        let mut chain = x
            .iter_mut()
            .take(len - stride)
            .skip(r)
            .step_by(stride)
            .rev();
        let Some(mut top) = chain.next() else {
            continue;
        };
        let mut carry = *top;
        for slot in chain {
            let x1 = *slot;
            *top = c * carry + s * x1;
            carry = c * x1 - s * carry;
            top = slot;
        }
        *top = carry;
    }
}

/// Spreads (`dir` 1) or unspreads (`dir` -1) a shape of `k` pulses over `blocks` blocks
/// (`exp_rotation`, 4.3.4.3).
fn rotate(x: &mut [f32], dir: i32, blocks: usize, k: usize, spread: u32) {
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
                rotate_pairs(chunk, stride2, s, c);
            }
            rotate_pairs(chunk, 1, c, s);
        } else {
            rotate_pairs(chunk, 1, c, -s);
            if stride2 != 0 {
                rotate_pairs(chunk, stride2, s, -c);
            }
        }
    }
}

#[cfg(test)]
mod tests;
