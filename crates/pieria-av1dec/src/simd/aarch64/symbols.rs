//! Symbols of four with NEON.

use std::arch::aarch64::{
    uint16x4_t, vadd_u16, vand_u16, vcge_u16, vcreate_u16, vdup_lane_u16, vdup_n_s16, vdup_n_u16,
    vget_lane_u64, vmull_u16, vreinterpret_s16_u16, vreinterpret_u16_s16, vreinterpret_u64_u16,
    vshl_s16, vshr_n_u16, vshrn_n_u32, vsub_u16,
};

use super::super::symbols::{Cdf4, Four, Job, Part, part_at, rate};

/// Says the processor has NEON: only [`run`] makes one.
#[derive(Debug, Clone, Copy)]
struct Neon(());

impl Four for Neon {
    #[inline(always)]
    fn read(self, cdf: &mut Cdf4, window: u64, range: u32, adapting: bool) -> Part {
        // SAFETY: the function needs NEON, which the processor has where `self` exists.
        unsafe { read(cdf, window, range, adapting) }
    }
}

/// [`super::super::symbols::run`].
#[target_feature(enable = "neon")]
pub(in super::super) fn run<J: Job>(job: J) -> J::Out {
    job.run(Neon(()))
}

/// The four lanes as a number, the first the lowest.
#[inline]
#[target_feature(enable = "neon")]
fn number(v: uint16x4_t) -> u64 {
    vget_lane_u64::<0>(vreinterpret_u64_u16(v))
}

/// [`Four::read`].
#[inline]
#[target_feature(enable = "neon")]
fn read(cdf: &mut Cdf4, window: u64, range: u32, adapting: bool) -> Part {
    let [c0, c1, c2, c3, count] = cdf;
    let [a, b, c, d] = [*c0, *c1, *c2, *c3].map(u64::from);
    let old = vcreate_u16(a | b << 16 | c << 32 | d << 48);
    let f = vsub_u16(vdup_n_u16(1 << 15), old);
    // `( ( R >> 8 ) * ( f >> 6 ) ) >> 1`, 65280 at most.
    let products = vmull_u16(vdup_n_u16((range >> 8) as u16), vshr_n_u16::<6>(f));
    let ends = vadd_u16(
        vshrn_n_u32::<1>(products),
        vcreate_u16(0x0000_0004_0008_000C),
    );
    // All ones in the lanes from the symbol on: the first whose end `SymbolValue` reaches.
    let from = vcge_u16(vdup_lane_u16::<3>(vcreate_u16(window)), ends);
    let at = number(from).trailing_zeros();
    if adapting {
        let (shift, add) = rate(*count);
        let moved = vreinterpret_s16_u16(vadd_u16(old, vand_u16(from, vcreate_u16(add))));
        let step = vshl_s16(moved, vdup_n_s16(-(shift as i16)));
        let new = number(vsub_u16(old, vreinterpret_u16_s16(step)));
        [*c0, *c1, *c2, *c3] = [0, 16, 32, 48].map(|at| (new >> at) as u16);
        *count += u16::from(*count < 32);
    }
    part_at(number(ends), range, at)
}
