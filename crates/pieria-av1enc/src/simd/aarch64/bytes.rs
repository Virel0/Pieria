//! A block's sum of absolute differences from bytes with NEON: sixteen to a register, their
//! differences added pairwise into eight 16-bit lanes of a register for each sixteen bytes
//! of a row, which four rows fill to 2,040 at most before they are gathered.

use std::arch::aarch64::{
    uint8x16_t, uint16x8_t, vabal_u8, vabdq_u8, vaddlvq_u16, vaddq_u16, vdupq_n_u16, vld1_u8,
    vld1q_u8, vpadalq_u8, vrhadd_u8, vrhaddq_u8,
};

use crate::simd::bytes::{Pair, sad_twin};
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

/// Adds to `acc` the absolute differences of the rows `s` and `a` of `N` bytes, 8 or a
/// multiple of 16 up to 64, or of `s` and the means of `a` and `with` rounded up.
#[inline]
#[target_feature(enable = "neon")]
fn add_row<const N: usize>(acc: &mut Sums, s: &[u8; N], a: &[u8; N], with: Option<&[u8; N]>) {
    if let (Some(s), Some(a), 8, [first, ..]) =
        (s.first_chunk::<8>(), a.first_chunk::<8>(), N, &mut *acc)
    {
        // SAFETY: each array holds the 8 bytes read.
        let (s, a) = unsafe { (vld1_u8(s.as_ptr()), vld1_u8(a.as_ptr())) };
        let a = match with.and_then(|w| w.first_chunk::<8>()) {
            // SAFETY: the array holds the 8 bytes read.
            Some(w) => vrhadd_u8(a, unsafe { vld1_u8(w.as_ptr()) }),
            None => a,
        };
        *first = vabal_u8(*first, s, a);
        return;
    }
    let (ps, pa) = (s.as_chunks::<16>().0, a.as_chunks::<16>().0);
    let pw = with.map(|w| w.as_chunks::<16>().0);
    for (i, ((x, y), acc)) in ps.iter().zip(pa).zip(acc).enumerate() {
        let (x, y) = (load(x), load(y));
        let y = match pw.and_then(|w| w.get(i)) {
            Some(w) => vrhaddq_u8(y, load(w)),
            None => y,
        };
        *acc = vpadalq_u8(*acc, vabdq_u8(x, y));
    }
}

/// The lanes of `acc` added up: each holds 2,040 at most after four rows.
#[inline]
#[target_feature(enable = "neon")]
fn gathered(acc: &Sums) -> u64 {
    let [a, b, c, d] = *acc;
    u64::from(vaddlvq_u16(vaddq_u16(vaddq_u16(a, b), vaddq_u16(c, d))))
}

/// [`crate::simd::bytes::sad`] for blocks of `N` bytes a side, 64 at most, whose rows lie
/// `N` bytes or more apart on both sides.
#[inline]
#[target_feature(enable = "neon")]
fn sized<const N: usize>(pair: &Pair<'_>, stop: u64) -> u64 {
    let ((block, apart), (against, stride)) = (pair.block, pair.against);
    // The rows the means are taken with, a row every `stride` like those of `against`.
    let mut with = match pair.mean_with {
        Some(after) => match against.get(after..) {
            Some(with) => Some(with.chunks(stride)),
            None => return 0,
        },
        None => None,
    };
    let mut against = against.chunks(stride);
    let mut total = 0u64;
    let mut acc = [vdupq_n_u16(0); 4];
    for (i, s) in block.chunks(apart).take(N).enumerate() {
        let w = match with.as_mut() {
            Some(rows) => match rows.next().and_then(|r| r.first_chunk::<N>()) {
                Some(w) => Some(w),
                None => break,
            },
            None => None,
        };
        let (Some(s), Some(a)) = (
            s.first_chunk::<N>(),
            against.next().and_then(|r| r.first_chunk::<N>()),
        ) else {
            break;
        };
        add_row(&mut acc, s, a, w);
        if i % LOOK == LOOK - 1 {
            total += gathered(&acc);
            acc = [vdupq_n_u16(0); 4];
            if total >= stop {
                break;
            }
        }
    }
    total + gathered(&acc)
}

/// [`crate::simd::bytes::sad`] with NEON, for the block sizes a search measures, on sides
/// whose rows don't overlap; any other block is summed as the twin sums it.
#[target_feature(enable = "neon")]
fn sad_neon(pair: &Pair<'_>, stop: u64) -> u64 {
    if pair.block.1 < pair.n || pair.against.1 < pair.n {
        return sad_twin(pair, stop);
    }
    match pair.n {
        8 => sized::<8>(pair, stop),
        16 => sized::<16>(pair, stop),
        32 => sized::<32>(pair, stop),
        64 => sized::<64>(pair, stop),
        _ => sad_twin(pair, stop),
    }
}
