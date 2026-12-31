//! A block's sum of absolute differences from bytes with NEON: sixteen to a register, their
//! differences added pairwise into eight 16-bit lanes of a register for each sixteen bytes
//! of a row, which four rows fill to 2,040 at most before they are gathered.

use std::arch::aarch64::{
    uint8x16_t, uint16x8_t, vabal_u8, vabdq_u8, vaddlvq_u16, vaddq_u16, vdupq_n_u16, vld1_u8,
    vld1q_u8, vpadalq_u8, vrhadd_u8, vrhaddq_u8,
};

use crate::simd::bytes::{Held, Pair, sad_twin};
use crate::simd::rows::LOOK;

/// [`crate::simd::bytes::sad`] on aarch64.
pub(in crate::simd) fn sad_bytes(pair: &Pair<'_>, stop: u64) -> u64 {
    neon!(sad_neon(pair, stop))
}

/// Sixteen bytes as a register.
#[inline]
#[target_feature(enable = "neon")]
fn load(v: &[u8; 16]) -> uint8x16_t {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { vld1q_u8(v.as_ptr()) }
}

/// The lanes a block's differences are added into: one register for each sixteen bytes of
/// a row, so that a row's additions don't wait for one another.
type Sums = [uint16x8_t; 4];

/// `acc` with the absolute differences of the rows `s` and `a` of `N` bytes added, 8 or a
/// multiple of 16 up to 64; if `MEAN`, of `s` and the means of `a` and `with` rounded up.
#[inline]
#[target_feature(enable = "neon")]
fn add_row<const N: usize, const MEAN: bool>(
    acc: Sums,
    s: &[u8; N],
    a: &[u8; N],
    with: &[u8; N],
) -> Sums {
    let mut acc = acc;
    if let (Some(s), Some(a), Some(w), 8, [first, ..]) = (
        s.first_chunk::<8>(),
        a.first_chunk::<8>(),
        with.first_chunk::<8>(),
        N,
        &mut acc,
    ) {
        // SAFETY: each array holds the 8 bytes read.
        let (s, a, w) = unsafe {
            (
                vld1_u8(s.as_ptr()),
                vld1_u8(a.as_ptr()),
                vld1_u8(w.as_ptr()),
            )
        };
        let a = if MEAN { vrhadd_u8(a, w) } else { a };
        *first = vabal_u8(*first, s, a);
        return acc;
    }
    let parts = s.as_chunks::<16>().0.iter().zip(a.as_chunks::<16>().0);
    for (((x, y), w), acc) in parts.zip(with.as_chunks::<16>().0).zip(&mut acc) {
        let y = if MEAN {
            vrhaddq_u8(load(y), load(w))
        } else {
            load(y)
        };
        *acc = vpadalq_u8(*acc, vabdq_u8(load(x), y));
    }
    acc
}

/// The lanes of `acc` added up: each holds 2,040 at most after four rows.
#[inline]
#[target_feature(enable = "neon")]
fn gathered(acc: Sums) -> u64 {
    let [a, b, c, d] = acc;
    u64::from(vaddlvq_u16(vaddq_u16(vaddq_u16(a, b), vaddq_u16(c, d))))
}

/// [`crate::simd::bytes::sad`] for blocks of `N` bytes a side, 64 at most, whose rows lie
/// `N` bytes or more apart on both sides, against the other side's bytes or, if `MEAN`,
/// their means with those `after` on.
#[inline]
#[target_feature(enable = "neon")]
fn sized<const N: usize, const MEAN: bool>(pair: &Pair<'_>, after: usize, stop: u64) -> u64 {
    let ((block, apart), (against, stride)) = (pair.block, pair.against);
    // Every row is there, checked here once; a side that ends early goes to the twin.
    let held = (
        Held::<N>::new(block, apart, N),
        Held::<N>::new(against, stride, N),
        against
            .get(after..)
            .and_then(|with| Held::<N>::new(with, stride, N)),
    );
    let (Some(block), Some(against), Some(with)) = held else {
        return sad_twin(pair, stop);
    };
    let mut total = 0u64;
    for first in (0..N).step_by(LOOK) {
        let mut acc = [vdupq_n_u16(0); 4];
        for i in first..first + LOOK {
            acc = add_row::<N, MEAN>(acc, block.row(i), against.row(i), with.row(i));
        }
        total += gathered(acc);
        if total >= stop {
            break;
        }
    }
    total
}

/// [`sized`] against the other side's bytes, or their means if `pair` says so.
#[inline]
#[target_feature(enable = "neon")]
fn either<const N: usize>(pair: &Pair<'_>, stop: u64) -> u64 {
    match pair.mean_with {
        Some(after) => sized::<N, true>(pair, after, stop),
        None => sized::<N, false>(pair, 0, stop),
    }
}

/// [`crate::simd::bytes::sad`] with NEON, for the block sizes a search measures, on sides
/// whose rows don't overlap; any other block is summed as the twin sums it.
#[target_feature(enable = "neon")]
fn sad_neon(pair: &Pair<'_>, stop: u64) -> u64 {
    if pair.block.1 < pair.n || pair.against.1 < pair.n {
        return sad_twin(pair, stop);
    }
    match pair.n {
        8 => either::<8>(pair, stop),
        16 => either::<16>(pair, stop),
        32 => either::<32>(pair, stop),
        64 => either::<64>(pair, stop),
        _ => sad_twin(pair, stop),
    }
}
