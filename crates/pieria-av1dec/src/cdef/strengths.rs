//! The strengths and taps of CDEF's block process (7.15.1) for an 8x8 block, from what its
//! 64x64 block chose and the direction and variance found for it.

use pieria_av1_tables::{CDEF_DIRECTIONS, CDEF_PRI_TAPS, CDEF_SEC_TAPS, CDEF_UV_DIR};

use crate::frame::FrameCtx;
use crate::simd::cdef::{SIDE, Taps};
use crate::util::{at, floor_log2};

/// What one plane of an 8x8 block is filtered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Strengths {
    pub(super) pri: i32,
    pub(super) sec: i32,
    pub(super) damping: i32,
    pub(super) dir: usize,
    /// How much of the bit depth is past 8.
    pub(super) up: u32,
}

/// The damping of a strength as [`constrained`] takes it.
pub(super) fn fall(threshold: i32, damping: i32) -> u32 {
    (damping - floor_log2(threshold as u32) as i32).clamp(0, 15) as u32
}

/// How far the two samples along each direction lie from the one filtered, in a [`Window`].
pub(super) type Steps = [[isize; 2]; 8];

/// [`Steps`], from `Cdef_Directions`.
pub(super) fn steps() -> Steps {
    std::array::from_fn(|dir| {
        [0, 1].map(|k| {
            let entry = |i: usize| isize::from(at(&CDEF_DIRECTIONS, (dir * 2 + k) * 2 + i));
            entry(0) * SIDE as isize + entry(1)
        })
    })
}

/// The taps of the strengths `s`, whose places are those of a [`Window`].
#[inline(always)]
pub(super) fn taps(steps: &Steps, s: Strengths) -> (Taps<1>, Taps<2>) {
    let parity = ((s.pri >> s.up) & 1) as usize;
    let weights = |table: &[u8]| [0, 1].map(|k| i16::from(at(table, parity * 2 + k)));
    let [near, far] = at(steps, s.dir & 7);
    let pri = Taps {
        places: [[near], [far]],
        weights: weights(&CDEF_PRI_TAPS),
        strength: s.pri as u16,
        shift: fall(s.pri, s.damping),
    };
    let [near, far] = at(steps, (s.dir + 6) & 7);
    let [near_after, far_after] = at(steps, (s.dir + 2) & 7);
    let sec = Taps {
        places: [[near, near_after], [far, far_after]],
        weights: weights(&CDEF_SEC_TAPS),
        strength: s.sec as u16,
        shift: fall(s.sec, s.damping),
    };
    (pri, sec)
}

/// What a 64x64 block's `cdef_idx` chose for a plane: its strengths at the frame's depth.
pub(super) fn chosen(f: &FrameCtx<'_>, idx: usize) -> [[i32; 2]; 2] {
    let cdef = &f.hdr.cdef;
    [
        [&cdef.cdef_y_pri_strength, &cdef.cdef_y_sec_strength],
        [&cdef.cdef_uv_pri_strength, &cdef.cdef_uv_sec_strength],
    ]
    .map(|plane| plane.map(|strengths| i32::from(at(strengths, idx)) << (f.bit_depth - 8)))
}

/// The strengths the CDEF block process filters luma and chroma with, for an 8x8 block whose
/// direction and variance are `found` and whose 64x64 block chose `chosen`.
#[inline(always)]
pub(super) fn strengths(
    f: &FrameCtx<'_>,
    [[y_pri, y_sec], [uv_pri, uv_sec]]: [[i32; 2]; 2],
    (y_dir, var): (usize, i32),
) -> [Strengths; 2] {
    let up = f.bit_depth - 8;
    let damping = i32::from(f.hdr.cdef.cdef_damping_minus_3) + 3 + up as i32;
    let var_strength = if var >> 6 != 0 {
        floor_log2((var >> 6) as u32).min(12) as i32
    } else {
        0
    };
    let luma = Strengths {
        pri: if var != 0 {
            (y_pri * (4 + var_strength) + 8) >> 4
        } else {
            0
        },
        sec: y_sec,
        damping,
        dir: if y_pri == 0 { 0 } else { y_dir },
        up,
    };
    let chroma = Strengths {
        pri: uv_pri,
        sec: uv_sec,
        damping: damping - 1,
        dir: if uv_pri == 0 {
            0
        } else {
            usize::from(at(&CDEF_UV_DIR, (f.sub_x * 2 + f.sub_y) * 8 + y_dir))
        },
        up,
    };
    [luma, chroma]
}
