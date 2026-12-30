//! aarch64: NEON, which every aarch64 processor has; checked for at run time all the same.

use std::arch::aarch64::{
    int16x8_t, int32x4_t, vabsq_s16, vaddq_s16, vaddq_s32, vandq_s16, vbslq_s16, vcgtq_s16,
    vcombine_s16, vdupq_n_s16, vdupq_n_s32, vget_low_s16, vld1_u8, vld1q_s32, vld1q_u16, vmaxq_s16,
    vmaxvq_u16, vminq_s16, vminvq_u16, vmlal_high_n_s16, vmlal_n_s16, vmovl_high_s16, vmovl_s16,
    vmovl_u8, vmovn_s32, vmovn_u16, vmull_high_n_s16, vmull_n_s16, vorrq_s16,
    vreinterpretq_s16_u16, vreinterpretq_s16_u64, vreinterpretq_u16_s16, vreinterpretq_u32_s16,
    vreinterpretq_u64_u32, vshlq_s16, vshlq_u16, vshrn_high_n_s32, vshrn_n_s32, vst1_u8, vst1q_s32,
    vst1q_u16, vsubq_s16, vsubq_s32, vtrn1q_s16, vtrn1q_u32, vtrn1q_u64, vtrn2q_s16, vtrn2q_u32,
    vtrn2q_u64,
};

pub(crate) mod bytes;
pub(crate) mod taps;

#[cfg(any(test, feature = "twins"))]
use super::Work;
use super::{Both, Job, Lanes};
use crate::transform::num::Num;

/// That the processor has NEON: nothing but asking it ([`Neon::ask`]) makes one, as the
/// field is private to this module.
mod asked {
    #[derive(Debug, Clone, Copy)]
    pub(crate) struct Neon(());

    impl Neon {
        /// Asks the processor.
        #[inline(always)]
        pub(crate) fn ask() -> Option<Self> {
            std::arch::is_aarch64_feature_detected!("neon").then_some(Self(()))
        }
    }
}

pub(crate) use asked::Neon;

/// [`super::run`].
#[target_feature(enable = "neon")]
pub(super) fn run<J: Job>(job: J, has: Neon) {
    job.run::<Words>(has);
}

/// Eight lanes of 16 bits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Words(int16x8_t, Neon);

/// Eight rows turned into the eight columns.
#[inline]
#[target_feature(enable = "neon")]
fn transposed([a, b, c, d, e, f, g, h]: [int16x8_t; 8]) -> [int16x8_t; 8] {
    // Pairs of rows by turns, then pairs of those, then halves.
    let two = |x, y| [vtrn1q_s16(x, y), vtrn2q_s16(x, y)].map(|v| vreinterpretq_u32_s16(v));
    let ([ab, ab1], [cd, cd1]) = (two(a, b), two(c, d));
    let ([ef, ef1], [gh, gh1]) = (two(e, f), two(g, h));
    let four = |x, y| [vtrn1q_u32(x, y), vtrn2q_u32(x, y)].map(|v| vreinterpretq_u64_u32(v));
    let ([p0, p2], [p1, p3]) = (four(ab, cd), four(ab1, cd1));
    let ([q0, q2], [q1, q3]) = (four(ef, gh), four(ef1, gh1));
    let whole = |x, y| [vtrn1q_u64(x, y), vtrn2q_u64(x, y)].map(|v| vreinterpretq_s16_u64(v));
    let ([r0, r4], [r1, r5]) = (whole(p0, q0), whole(p1, q1));
    let ([r2, r6], [r3, r7]) = (whole(p2, q2), whole(p3, q3));
    [r0, r1, r2, r3, r4, r5, r6, r7]
}

#[inline]
#[target_feature(enable = "neon")]
fn load_bytes(from: &[u8; 8]) -> int16x8_t {
    // SAFETY: the array holds the 8 bytes read.
    vreinterpretq_s16_u16(vmovl_u8(unsafe { vld1_u8(from.as_ptr()) }))
}

#[inline]
#[target_feature(enable = "neon")]
fn load_words(from: &[u16; 8]) -> int16x8_t {
    // SAFETY: the array holds the 16 bytes read.
    vreinterpretq_s16_u16(unsafe { vld1q_u16(from.as_ptr()) })
}

#[inline]
#[target_feature(enable = "neon")]
fn store_bytes(v: int16x8_t) -> [u8; 8] {
    let mut to = [0; 8];
    // SAFETY: the array holds the 8 bytes written.
    unsafe { vst1_u8(to.as_mut_ptr(), vmovn_u16(vreinterpretq_u16_s16(v))) };
    to
}

#[inline]
#[target_feature(enable = "neon")]
fn store_words(v: int16x8_t) -> [u16; 8] {
    let mut to = [0; 8];
    // SAFETY: the array holds the 16 bytes written.
    unsafe { vst1q_u16(to.as_mut_ptr(), vreinterpretq_u16_s16(v)) };
    to
}

impl Lanes for Words {
    type Has = Neon;
    type Sixteen = bytes::Sixteen;

    #[inline(always)]
    fn splat(has: Neon, v: i16) -> Self {
        // SAFETY: the function needs NEON, which `has` says the processor has, here and in
        // the functions below that of `self`.
        Self(unsafe { vdupq_n_s16(v) }, has)
    }

    #[inline(always)]
    fn plus(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vaddq_s16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn minus(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vsubq_s16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn apart(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vabsq_s16(self.minus(other).0) }, self.1)
    }

    #[inline(always)]
    fn larger(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vmaxq_s16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn smaller(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vminq_s16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn shr(self, n: u32) -> Self {
        // Miri doesn't run the instruction, here and below: a lane at a time, there.
        if cfg!(miri) {
            let shifted = self.words().map(|v| ((v as i16) >> n) as u16);
            return Self::from_words(self.1, &shifted);
        }
        // SAFETY: as in `splat`. A shift left by a negative count is a shift right.
        Self(
            unsafe { vshlq_s16(self.0, vdupq_n_s16(-(n as i16))) },
            self.1,
        )
    }

    #[inline(always)]
    fn shr_unsigned(self, n: u32) -> Self {
        if cfg!(miri) {
            return Self::from_words(self.1, &self.words().map(|v| v >> n));
        }
        // SAFETY: as in `splat`.
        let shifted = unsafe { vshlq_u16(vreinterpretq_u16_s16(self.0), vdupq_n_s16(-(n as i16))) };
        // SAFETY: as in `splat`.
        Self(unsafe { vreinterpretq_s16_u16(shifted) }, self.1)
    }

    #[inline(always)]
    fn above(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(
            unsafe { vreinterpretq_s16_u16(vcgtq_s16(self.0, other.0)) },
            self.1,
        )
    }

    #[inline(always)]
    fn and(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vandq_s16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn or(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vorrq_s16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn pick(self, mask: Self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        let picked = unsafe { vbslq_s16(vreinterpretq_u16_s16(mask.0), self.0, other.0) };
        Self(picked, self.1)
    }

    #[inline(always)]
    fn any(self) -> bool {
        // SAFETY: as in `splat`.
        unsafe { vmaxvq_u16(vreinterpretq_u16_s16(self.0)) != 0 }
    }

    #[inline(always)]
    fn all(self) -> bool {
        // SAFETY: as in `splat`.
        unsafe { vminvq_u16(vreinterpretq_u16_s16(self.0)) == u16::MAX }
    }

    #[inline(always)]
    fn from_bytes(has: Neon, from: &[u8; 8]) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { load_bytes(from) }, has)
    }

    #[inline(always)]
    fn from_words(has: Neon, from: &[u16; 8]) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { load_words(from) }, has)
    }

    #[inline(always)]
    fn bytes(self) -> [u8; 8] {
        // SAFETY: as in `splat`.
        unsafe { store_bytes(self.0) }
    }

    #[inline(always)]
    fn words(self) -> [u16; 8] {
        // SAFETY: as in `splat`.
        unsafe { store_words(self.0) }
    }

    #[inline(always)]
    fn turned(rows: [Self; 8]) -> [Self; 8] {
        let has = rows[0].1;
        // SAFETY: as in `splat`.
        unsafe { transposed(rows.map(|row| row.0)) }.map(|column| Self(column, has))
    }

    #[inline(always)]
    fn within<J: Job>(has: Neon, job: J) {
        // SAFETY: the function needs NEON, which `has` says the processor has.
        unsafe { run(job, has) }
    }
}

/// [`super::work`].
#[cfg(any(test, feature = "twins"))]
#[target_feature(enable = "neon")]
pub(super) fn work<W: Work>(work: W, has: Neon) {
    work.run::<Words>(has);
}

impl Num for Words {
    type Has = Neon;
    type Wide = [int32x4_t; 2];
    const LANES: usize = 8;

    #[inline(always)]
    fn splat(has: Neon, value: i32) -> Self {
        // SAFETY: the function needs NEON, which `has` says the processor has, here and in
        // the functions below that of `self`.
        Self(unsafe { vdupq_n_s16(value as i16) }, has)
    }

    #[inline(always)]
    fn load(has: Neon, from: &[i32]) -> Self {
        let mut eight = [0i32; 8];
        eight.iter_mut().zip(from).for_each(|(lane, &v)| *lane = v);
        let [low, high] = *eight.as_chunks::<4>().0 else {
            return <Self as Num>::splat(has, 0);
        };
        // SAFETY: as in `splat`; each array holds the 16 bytes read.
        let narrowed = unsafe {
            vcombine_s16(
                vmovn_s32(vld1q_s32(low.as_ptr())),
                vmovn_s32(vld1q_s32(high.as_ptr())),
            )
        };
        Self(narrowed, has)
    }

    #[inline(always)]
    fn store(self, to: &mut [i32]) {
        let mut eight = [0i32; 8];
        if let [low, high] = eight.as_chunks_mut::<4>().0 {
            // SAFETY: as in `splat`; each array holds the 16 bytes written.
            unsafe {
                vst1q_s32(low.as_mut_ptr(), vmovl_s16(vget_low_s16(self.0)));
                vst1q_s32(high.as_mut_ptr(), vmovl_high_s16(self.0));
            }
        }
        to.iter_mut().zip(eight).for_each(|(slot, v)| *slot = v);
    }

    #[inline(always)]
    fn add(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vaddq_s16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn sub(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vsubq_s16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn shift(self, n: u32) -> Self {
        Lanes::shr(self, n)
    }

    #[inline(always)]
    fn madd(self, other: Self, c: i32, d: i32) -> [int32x4_t; 2] {
        let (c, d) = (c as i16, d as i16);
        // SAFETY: as in `splat`.
        unsafe {
            let low = vmull_n_s16(vget_low_s16(self.0), c);
            let high = vmull_high_n_s16(self.0, c);
            if d == 0 {
                return [low, high];
            }
            [
                vmlal_n_s16(low, vget_low_s16(other.0), d),
                vmlal_high_n_s16(high, other.0, d),
            ]
        }
    }

    #[inline(always)]
    fn wide_add([a, b]: [int32x4_t; 2], [c, d]: [int32x4_t; 2]) -> [int32x4_t; 2] {
        // SAFETY: a wide number comes from `madd` alone, whose `self` says the processor
        // has NEON.
        unsafe { [vaddq_s32(a, c), vaddq_s32(b, d)] }
    }

    #[inline(always)]
    fn wide_sub([a, b]: [int32x4_t; 2], [c, d]: [int32x4_t; 2]) -> [int32x4_t; 2] {
        // SAFETY: as in `wide_add`.
        unsafe { [vsubq_s32(a, c), vsubq_s32(b, d)] }
    }

    #[inline(always)]
    fn narrow(has: Neon, [low, high]: [int32x4_t; 2]) -> Self {
        // SAFETY: as in `splat`. The sum wraps and the narrowing keeps the low bits, as
        // the arrays do.
        let narrowed = unsafe {
            let round = vdupq_n_s32(1 << 13);
            let low = vshrn_n_s32::<14>(vaddq_s32(low, round));
            vshrn_high_n_s32::<14>(low, vaddq_s32(high, round))
        };
        Self(narrowed, has)
    }
}

/// [`super::both`].
#[target_feature(enable = "neon")]
pub(super) fn both<B: Both>(work: B, has: Neon) {
    work.run::<Words>(has);
}
