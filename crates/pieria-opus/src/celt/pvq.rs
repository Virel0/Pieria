//! The shape of a band: a pyramid vector quantizer codeword of `k` pulses in `n` dimensions
//! (RFC 6716, 4.3.4.2), turned into a unit vector and spread by rotations (4.3.4.3).

use crate::range::RangeDecoder;

/// The most dimensions a codeword has: the widest band at the longest transform.
const MAX_N: usize = 176;
/// The most pulses a codeword has: 40 pseudo-pulses.
const MAX_K: usize = 128;

/// V(n, k), the number of codewords of `k` pulses in `n` dimensions, for every `n` and `k` a
/// band can have, in rows of `MAX_K + 1` by `n`: V(0, 0) = 1, V(0, k) = 0, V(n, 0) = 1 and
/// V(n, k) = V(n-1, k) + V(n, k-1) + V(n-1, k-1) (4.3.4.2). Codebooks a frame can code have
/// fewer than 2^32 codewords; larger ones are held as `u32::MAX`, which no codebook reaches.
/// Built once, the first time a decoder needs it.
fn codebook_sizes() -> &'static [u32] {
    static TABLE: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let row = MAX_K + 1;
        let mut table = vec![0u32; (MAX_N + 1) * row];
        let mut prev = vec![0u32; row];
        if let Some(v) = prev.first_mut() {
            *v = 1;
        }
        for (i, cur) in table.chunks_exact_mut(row).enumerate() {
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
        .get(n * (MAX_K + 1) + k)
        .copied()
        .unwrap_or(u32::MAX)
}

/// Decodes a codeword of `k` pulses in `y.len()` dimensions into `y` (4.3.4.2). Gives false if
/// the codebook is too large to code, which the allocation never asks for; `y` is then left at
/// zero.
pub(super) fn decode_pulses(rd: &mut RangeDecoder<'_>, y: &mut [i32], k: usize) -> bool {
    let n = y.len();
    let total = v(n, k);
    if total < 2 || total == u32::MAX {
        y.fill(0);
        return false;
    }
    // Every V below is at most V(n, k), so none is saturated.
    let table = codebook_sizes();
    let at = |rest: usize, k: usize| table.get(rest * (MAX_K + 1) + k).copied().unwrap_or(0);
    let mut i = rd.uint(total);
    let mut k = k;
    for (j, out) in y.iter_mut().enumerate() {
        let rest = n - j - 1;
        let here = at(rest, k);
        let mut p = ((u64::from(here) + u64::from(at(rest + 1, k))) >> 1) as u32;
        let negative = i >= p;
        if negative {
            i -= p;
        }
        let k0 = k;
        p -= here;
        while p > i && k > 0 {
            k -= 1;
            p -= at(rest, k);
        }
        let mag = (k0 - k) as i32;
        *out = if negative { -mag } else { mag };
        i -= p;
    }
    true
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
