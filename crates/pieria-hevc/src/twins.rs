//! The vector code beside its twins in plain Rust, for the `hevc_simd` fuzz target to compare
//! and for timing one against the other (see `docs/decisions/simd.md`). Not part of the
//! crate's interface. Each function runs the vector code where `vector` is set and the
//! processor has the instructions, and the twin otherwise.

use crate::inter::interp::{self, Source, Taps};
use crate::inter::{CHROMA, LUMA};
use crate::simd;
use crate::transform::{Kind, stage as twin};

/// What an interpolation filter reads.
#[derive(Debug, Clone, Copy)]
pub enum From<'a> {
    /// Bytes to filter across.
    AcrossBytes(&'a [u8]),
    /// The same to filter down.
    DownBytes(&'a [u8]),
    /// Samples of 10 bits, none above 1023, to filter across.
    Across(&'a [u16]),
    /// The same to filter down.
    Down(&'a [u16]),
    /// What a filter across left, to filter down.
    Again(&'a [i16]),
}

/// Runs `$body` with `$t` the taps' array.
macro_rules! with {
    ($taps:expr, $t:ident => $body:expr) => {
        match $taps {
            Taps::Eight($t) => $body,
            Taps::Four($t) => $body,
        }
    };
}

/// Filters the `wh` samples, even numbers of at most 64, from place `at` of `from`, whose lines
/// are `stride` apart, into `out`: with luma's filter `fraction` (1 to 3), or from 4 on
/// chroma's `fraction` - 3 (1 to 7). `from` must hold every sample the filter reads.
pub fn filter(
    vector: bool,
    from: From<'_>,
    [at, stride]: [usize; 2],
    wh: [usize; 2],
    fraction: usize,
    out: &mut [i16],
) {
    let filter = LUMA.iter().chain(CHROMA.iter().skip(1)).nth(fraction);
    let taps = Taps::of(filter.unwrap_or(&[0; 8]));
    with!(&taps, t => match (from, vector) {
        (From::AcrossBytes(data), true) => {
            simd::across_bytes(Source { data, at, stride }, wh, t, out);
        }
        (From::AcrossBytes(data), _) => {
            interp::across(Source { data, at, stride }, wh, t, 0, out);
        }
        (From::DownBytes(data), true) => {
            simd::down_bytes(Source { data, at, stride }, wh, t, out);
        }
        (From::DownBytes(data), _) => interp::down(Source { data, at, stride }, wh, t, 0, out),
        (From::Across(data), true) => simd::across_words(Source { data, at, stride }, wh, t, 2, out),
        (From::Across(data), _) => interp::across(Source { data, at, stride }, wh, t, 2, out),
        (From::Down(data), true) => simd::down_words(Source { data, at, stride }, wh, t, 2, out),
        (From::Down(data), _) => interp::down(Source { data, at, stride }, wh, t, 2, out),
        (From::Again(data), true) => simd::down_again(Source { data, at, stride }, wh, t, out),
        (From::Again(data), _) => interp::down_again(Source { data, at, stride }, wh, t, out),
    });
}

/// Transforms the first `columns` columns of the block `input`, `n` (4, 8, 16 or 32) by `n`,
/// whose lines past the first `used` are zero, by the inverse DCT or, where `sine` is set, for
/// an `n` of 4, the inverse DST. Each column becomes a line of `out`, rounded by `shift`; what
/// the lines past `columns` are left with may differ.
pub fn stage(
    vector: bool,
    sine: bool,
    input: &[i16],
    n: usize,
    [used, columns]: [usize; 2],
    shift: u32,
    out: &mut [i16],
) {
    let kind = if sine { Kind::Dst } else { Kind::Dct };
    if vector {
        simd::stage(kind, input, n, [used, columns], shift, out);
    } else {
        twin::run(kind, input, n, [used, columns], shift, out);
    }
}
