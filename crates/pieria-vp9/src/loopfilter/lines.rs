//! The sample filtering process (8.8.5) on one line of samples across an edge, as the
//! specification words it: what the filter that takes eight lines at once is checked
//! against.

#[cfg(any(test, feature = "twins"))]
use crate::util::{at, put};

/// The strength of the filtering of an edge (8.8.4), scaled to the bit depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Strength {
    pub(crate) limit: i32,
    pub(crate) blimit: i32,
    pub(crate) thresh: i32,
    /// `BitDepth`.
    pub(crate) bit_depth: u32,
}

/// `filter4_clamp( value )`.
#[cfg(any(test, feature = "twins"))]
fn clamp4(value: i32, bit_depth: u32) -> i32 {
    let half = 1 << (bit_depth - 1);
    value.clamp(-half, half - 1)
}

/// The narrow filter process (8.8.5.2) on `s`, the eight samples each side of the edge
/// (`s[ 7 ]` is `p0`, `s[ 8 ]` is `q0`).
#[cfg(any(test, feature = "twins"))]
fn narrow(s: &mut [i32; 16], hev: bool, bit_depth: u32) {
    let bias = 0x80 << (bit_depth - 8);
    let (ps1, ps0, qs0, qs1) = (s[6] - bias, s[7] - bias, s[8] - bias, s[9] - bias);
    let filter = if hev { clamp4(ps1 - qs1, bit_depth) } else { 0 };
    let filter = clamp4(filter + 3 * (qs0 - ps0), bit_depth);
    let filter1 = clamp4(filter + 4, bit_depth) >> 3;
    let filter2 = clamp4(filter + 3, bit_depth) >> 3;
    s[8] = clamp4(qs0 - filter1, bit_depth) + bias;
    s[7] = clamp4(ps0 + filter2, bit_depth) + bias;
    if !hev {
        let filter = (filter1 + 1) >> 1;
        s[9] = clamp4(qs1 - filter, bit_depth) + bias;
        s[6] = clamp4(ps1 + filter, bit_depth) + bias;
    }
}

/// The wide filter process (8.8.5.3) on `s`, `log2_size` being 3 or 4.
#[cfg(any(test, feature = "twins"))]
fn wide(s: &mut [i32; 16], log2_size: u32) {
    let n = (1i32 << (log2_size - 1)) - 1;
    let old = *s;
    let get = |k: i32| at(&old, (8 + k) as usize);
    for i in -n..n {
        let mut t = get(i);
        for j in -n..=n {
            t += get((i + j).clamp(-(n + 1), n));
        }
        put(
            s,
            (8 + i) as usize,
            (t + (1 << (log2_size - 1))) >> log2_size,
        );
    }
}

/// Filters `s`, the eight samples each side of an edge (`s[ 7 ]` is `p0`, `s[ 8 ]` is
/// `q0`), with a filter of `size` at most (0 for 4 samples, 1 for 8, 2 for 16): how many
/// samples each side may have changed.
#[cfg(any(test, feature = "twins"))]
pub(crate) fn filter(s: &mut [i32; 16], size: u8, k: Strength) -> usize {
    let d = |a: usize, b: usize| (at(s, a) - at(s, b)).abs();
    let shift = k.bit_depth - 8;
    let (limit, blimit, thresh) = (k.limit << shift, k.blimit << shift, k.thresh << shift);
    let outside = d(4, 5) > limit
        || d(5, 6) > limit
        || d(6, 7) > limit
        || d(9, 8) > limit
        || d(10, 9) > limit
        || d(11, 10) > limit
        || d(7, 8) * 2 + d(6, 9) / 2 > blimit;
    if outside {
        return 0;
    }
    let hev = d(6, 7) > thresh || d(9, 8) > thresh;
    let one = 1 << shift;
    let flat = size >= 1
        && d(6, 7) <= one
        && d(9, 8) <= one
        && d(5, 7) <= one
        && d(10, 8) <= one
        && d(4, 7) <= one
        && d(11, 8) <= one;
    if !flat {
        narrow(s, hev, k.bit_depth);
        return 2;
    }
    let flat2 = size >= 2 && (0..4).all(|i| d(i, 7) <= one) && (12..16).all(|i| d(i, 8) <= one);
    if flat2 {
        wide(s, 4);
        7
    } else {
        wide(s, 3);
        3
    }
}
