//! The lanes of the inverse transforms with NEON.
//!
//! The functions of the trait can't ask for the instructions themselves, so each calls one
//! that does. That is sound because every value of the two types holds what only asking the
//! processor makes, [`Neon`].

use std::arch::aarch64::{
    int16x4_t, int16x8_t, int32x4_t, uint16x8_t, vaddq_s16, vaddq_s32, vcombine_s16, vdup_n_s16,
    vdupq_n_s16, vdupq_n_s32, vget_high_s16, vget_low_s16, vld1_s16, vld1_u8, vld1q_s16, vld1q_s32,
    vld1q_u16, vmaxq_s16, vmaxq_s32, vminq_s16, vminq_s32, vmlal_n_s16, vmovl_s16, vmovl_u8,
    vmovn_s32, vmull_n_s16, vmulq_n_s32, vnegq_s16, vnegq_s32, vqaddq_s16, vqmovn_s32, vqmovun_s16,
    vqsubq_s16, vreinterpret_s16_s32, vreinterpret_s32_s16, vreinterpretq_s16_u16,
    vreinterpretq_u16_s16, vrshrn_n_s32, vshlq_s16, vshlq_s32, vshrq_n_s16, vshrq_n_s32, vst1_s16,
    vst1_u8, vst1q_s16, vst1q_u16, vsubq_s32, vtrn1_s16, vtrn1_s32, vtrn2_s16, vtrn2_s32,
};

use super::super::transform::Job;
use super::{Neon, transposed};
use crate::picture::Either;
use crate::plane::Sample;
use crate::transform::lanes::SINPI;
use crate::transform::steps::{Held, Kind, Lanes, inverse};

mod eight;
mod four;

/// [`super::super::transform::narrow`].
#[target_feature(enable = "neon")]
pub(in super::super) fn narrow<J: Job>(job: J, has: Neon) {
    job.run::<Eight>(has);
}

/// [`super::super::transform::wide`].
#[target_feature(enable = "neon")]
pub(in super::super) fn wide<J: Job>(job: J, has: Neon) {
    job.run::<Four>(has);
}

/// [`inverse`] compiled for the instructions.
#[target_feature(enable = "neon")]
fn inverse_with<V: Lanes>(kind: Kind, n: u32, end: usize, t: &mut [V; 64], held: Held) {
    inverse(kind, n, end, t, held);
}

/// The functions of [`Lanes`], each the one of the same name in `$with`.
macro_rules! lanes {
    ($with:ident) => {
        type Has = Neon;

        #[inline(always)]
        fn from_coefs(has: Neon, from: &[i32]) -> Self {
            // SAFETY: the function needs NEON, which `has` says the processor has.
            unsafe { $with::from_coefs(has, from) }
        }

        #[inline(always)]
        fn from_mids(has: Neon, from: &[i16]) -> Self {
            // SAFETY: as above.
            unsafe { $with::from_mids(has, from) }
        }

        #[inline(always)]
        fn rotated(self, other: Self, cos: i32, sin: i32) -> (Self, Self) {
            // SAFETY: the function needs NEON, which what every value of the type holds says
            // the processor has, here and in the functions below.
            unsafe { $with::rotated(self, other, cos, sin) }
        }

        #[inline(always)]
        fn scaled(self, by: i32) -> Self {
            // SAFETY: as above.
            unsafe { $with::scaled(self, by) }
        }

        #[inline(always)]
        fn sum_difference(self, other: Self, held: Held) -> (Self, Self) {
            // SAFETY: as above.
            unsafe { $with::sum_difference(self, other, held) }
        }

        #[inline(always)]
        fn negated(self) -> Self {
            // SAFETY: as above.
            unsafe { $with::negated(self) }
        }

        #[inline(always)]
        fn shifted(self, by: u32) -> Self {
            // SAFETY: as above.
            unsafe { $with::shifted(self, by) }
        }

        #[inline(always)]
        fn adst4(t: [Self; 4]) -> [Self; 4] {
            // SAFETY: as above.
            unsafe { $with::adst4(t) }
        }

        #[inline(always)]
        fn inverse(kind: Kind, n: u32, end: usize, t: &mut [Self; 64], held: Held) {
            // SAFETY: as above.
            unsafe { inverse_with(kind, n, end, t, held) }
        }

        #[inline(always)]
        fn put_mids(t: &[Self], reversed: bool, shift: u32, mids: &mut [i16], stride: usize) {
            if t.is_empty() {
                return;
            }
            // SAFETY: as above.
            unsafe { $with::put_mids(t, reversed, shift, mids, stride) }
        }

        #[inline(always)]
        fn add_to<T: Sample>(self, samples: &mut [T], max: u16) {
            // SAFETY: as above.
            unsafe { $with::add_to(self, samples, max) }
        }
    };
}

/// Eight lanes of 16 bits.
#[derive(Debug, Clone, Copy)]
struct Eight(int16x8_t, Neon);

/// Four lanes of 32 bits.
#[derive(Debug, Clone, Copy)]
struct Four(int32x4_t, Neon);

impl Lanes for Eight {
    const COUNT: usize = 8;
    lanes!(eight);
}

impl Lanes for Four {
    const COUNT: usize = 4;
    lanes!(four);
}

/// The first `N` numbers of `from`, zeros where it ends.
#[inline(always)]
fn first<T: Copy + Default, const N: usize>(from: &[T]) -> [T; N] {
    if let Some(all) = from.first_chunk() {
        return *all;
    }
    let mut some = [T::default(); N];
    some.iter_mut().zip(from).for_each(|(to, &v)| *to = v);
    some
}

/// Four numbers of 32 bits.
#[inline]
#[target_feature(enable = "neon")]
fn load_four(from: &[i32; 4]) -> int32x4_t {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { vld1q_s32(from.as_ptr()) }
}

/// Eight numbers of 16 bits.
#[inline]
#[target_feature(enable = "neon")]
fn load_eight(from: &[i16; 8]) -> int16x8_t {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { vld1q_s16(from.as_ptr()) }
}

/// Four numbers of 16 bits.
#[inline]
#[target_feature(enable = "neon")]
fn load_half(from: &[i16; 4]) -> int16x4_t {
    // SAFETY: the array holds the 8 bytes read.
    unsafe { vld1_s16(from.as_ptr()) }
}

/// The eight lanes of 16 bits into `to`.
#[inline]
#[target_feature(enable = "neon")]
fn store_eight(to: &mut [i16; 8], v: int16x8_t) {
    // SAFETY: the array holds the 16 bytes written.
    unsafe { vst1q_s16(to.as_mut_ptr(), v) }
}

/// Four lanes of 16 bits into `to`.
#[inline]
#[target_feature(enable = "neon")]
fn store_half(to: &mut [i16; 4], v: int16x4_t) {
    // SAFETY: the array holds the 8 bytes written.
    unsafe { vst1_s16(to.as_mut_ptr(), v) }
}

/// `Round2( x, 12 )` of four lanes, the sum wrapping as the twin's.
#[inline]
#[target_feature(enable = "neon")]
fn round12(x: int32x4_t) -> int32x4_t {
    vshrq_n_s32::<12>(vaddq_s32(x, vdupq_n_s32(1 << 11)))
}

/// Adds `v` to the first eight samples of `samples`, or to as many as there are, each held
/// to `max`.
#[inline]
#[target_feature(enable = "neon")]
fn add_residual<T: Sample>(samples: &mut [T], v: int16x8_t, max: u16) {
    let hold = |old: uint16x8_t| {
        let sum = vqaddq_s16(vreinterpretq_s16_u16(old), v);
        vminq_s16(vmaxq_s16(sum, vdupq_n_s16(0)), vdupq_n_s16(max as i16))
    };
    match T::either_mut(samples) {
        Either::Bytes(samples) => {
            let mut some = first::<u8, 8>(samples);
            // SAFETY: the array holds the 8 bytes read.
            let held = vqmovun_s16(hold(vmovl_u8(unsafe { vld1_u8(some.as_ptr()) })));
            match samples.first_chunk_mut::<8>() {
                // SAFETY: the array holds the 8 bytes written, here and below.
                Some(all) => unsafe { vst1_u8(all.as_mut_ptr(), held) },
                None => {
                    unsafe { vst1_u8(some.as_mut_ptr(), held) };
                    samples.iter_mut().zip(some).for_each(|(s, v)| *s = v);
                }
            }
        }
        Either::Words(samples) => {
            let mut some = first::<u16, 8>(samples);
            // SAFETY: the array holds the 16 bytes read.
            let held = vreinterpretq_u16_s16(hold(unsafe { vld1q_u16(some.as_ptr()) }));
            match samples.first_chunk_mut::<8>() {
                // SAFETY: the array holds the 16 bytes written, here and below.
                Some(all) => unsafe { vst1q_u16(all.as_mut_ptr(), held) },
                None => {
                    unsafe { vst1q_u16(some.as_mut_ptr(), held) };
                    samples.iter_mut().zip(some).for_each(|(s, v)| *s = v);
                }
            }
        }
    }
}
