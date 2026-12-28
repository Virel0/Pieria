//! The loop filter's lanes with NEON.
//!
//! The functions of the traits can't ask for the instructions themselves, so each calls one
//! that does. That is sound because every value of the type holds what only asking the
//! processor makes, [`Neon`].

use std::arch::aarch64::{
    int16x8_t, vaddq_s16, vandq_s16, vbicq_s16, vcgtq_s16, vdupq_n_s16, vget_lane_u64, vld1_u8,
    vmaxq_s16, vmaxvq_u16, vminq_s16, vmovl_u8, vmovn_u16, vreinterpret_u64_u8,
    vreinterpretq_s16_u16, vreinterpretq_u16_s16, vshrq_n_s16, vsubq_s16,
};

use super::{Neon, load, store, transposed};
use crate::deblock::lines::{Eight, Job, Lanes, eight, put_eight};
use crate::picture::Either;
use crate::plane::Sample;

/// Eight samples of 8 bits in the lanes of a register.
#[inline]
#[target_feature(enable = "neon")]
fn load_bytes(from: &[u8; 8]) -> int16x8_t {
    // SAFETY: the array holds the 8 bytes read.
    vreinterpretq_s16_u16(vmovl_u8(unsafe { vld1_u8(from.as_ptr()) }))
}

/// The low 8 bits of each lane of a register into `to`.
#[inline]
#[target_feature(enable = "neon")]
fn store_bytes(to: &mut [u8; 8], v: int16x8_t) {
    let low = vmovn_u16(vreinterpretq_u16_s16(v));
    *to = vget_lane_u64::<0>(vreinterpret_u64_u8(low)).to_le_bytes();
}

/// [`super::super::deblock::run`].
#[target_feature(enable = "neon")]
pub(in super::super) fn run<J: Job>(job: J, has: Neon) {
    job.run::<Words>(has);
}

/// Eight lanes of 16 bits.
#[derive(Debug, Clone, Copy)]
struct Words(int16x8_t, Neon);

impl Lanes for Words {
    type Has = Neon;

    #[inline(always)]
    fn has(self) -> Neon {
        self.1
    }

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
    fn halved<const BY: i32>(self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vshrq_n_s16::<BY>(self.0) }, self.1)
    }

    #[inline(always)]
    fn and(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vandq_s16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn cleared(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vbicq_s16(other.0, self.0) }, self.1)
    }

    #[inline(always)]
    fn exceeds(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        let mask = unsafe { vcgtq_s16(self.0, other.0) };
        // SAFETY: as in `splat`.
        Self(unsafe { vreinterpretq_s16_u16(mask) }, self.1)
    }

    #[inline(always)]
    fn any(self) -> bool {
        // SAFETY: as in `splat`.
        unsafe { vmaxvq_u16(vreinterpretq_u16_s16(self.0)) != 0 }
    }
}

impl Eight for Words {
    #[inline(always)]
    fn load(has: Neon, from: &[u16; 8]) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vreinterpretq_s16_u16(load(from)) }, has)
    }

    #[inline(always)]
    fn store(self) -> [u16; 8] {
        let mut to = [0; 8];
        // SAFETY: as in `splat`.
        unsafe { store(&mut to, vreinterpretq_u16_s16(self.0)) };
        to
    }

    #[inline(always)]
    fn take<T: Sample>(has: Neon, row: &[T]) -> Self {
        // SAFETY: as in `splat`.
        let whole = match T::either(row) {
            Either::Bytes(row) => row.first_chunk().map(|row| unsafe { load_bytes(row) }),
            Either::Words(row) => row
                .first_chunk()
                .map(|row| unsafe { vreinterpretq_s16_u16(load(row)) }),
        };
        whole.map_or_else(|| Self::load(has, &eight(row)), |row| Self(row, has))
    }

    #[inline(always)]
    fn give<T: Sample>(self, row: &mut [T]) {
        // SAFETY: as in `splat`.
        let whole = match T::either_mut(row) {
            Either::Bytes(row) => row
                .first_chunk_mut()
                .map(|row| unsafe { store_bytes(row, self.0) }),
            Either::Words(row) => row
                .first_chunk_mut()
                .map(|row| unsafe { store(row, vreinterpretq_u16_s16(self.0)) }),
        };
        if whole.is_none() {
            put_eight(row, self.store());
        }
    }

    #[inline(always)]
    fn turned(rows: [Self; 8]) -> [Self; 8] {
        let [Self(_, has), ..] = rows;
        // SAFETY: as in `splat`.
        unsafe { transposed(rows.map(|row| row.0)) }.map(|row| Self(row, has))
    }
}
