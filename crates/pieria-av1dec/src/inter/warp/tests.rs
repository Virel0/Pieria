//! The block warp against the loops of the specification.

use pieria_core::Limits;

use super::*;
use crate::plane::Plane;

/// The block warp process (7.11.3.5) a sample at a time, as the specification lists it.
fn block_warp_listed<T: Sample>(
    reference: Lines<'_, T>,
    g: &Geometry,
    warp: &Warp,
    rounding: Rounding,
    pred: &mut [i16],
) {
    let shear = warp.shear;
    let (last_x, last_y) = (g.last_x as i64, g.last_y as i64);
    let taps = |offset: i64| {
        let at = (round2(offset as i32, DIFF_PREC_BITS) as i64 + PIXEL_PREC_SHIFTS).clamp(0, 192)
            as usize;
        WARPED_FILTERS.get(at * 8..at * 8 + 8).unwrap_or_default()
    };
    for i8 in 0..g.h.div_ceil(8) {
        for j8 in 0..g.w.div_ceil(8) {
            let (x4, y4) = warp.centre(g, j8 * 8, i8 * 8);
            let (ix4, sx4) = (x4 >> PREC_BITS, x4 & ((1 << PREC_BITS) - 1));
            let (iy4, sy4) = (y4 >> PREC_BITS, y4 & ((1 << PREC_BITS) - 1));
            let mut intermediate = [[0i32; 8]; 15];
            for (row, i1) in intermediate.iter_mut().zip(-7i64..8) {
                let y = (iy4 + i1).clamp(0, last_y) as usize;
                for (out, i2) in row.iter_mut().zip(-4i64..4) {
                    let filter = taps(sx4 + shear.alpha * i2 + shear.beta * i1);
                    let mut s = 0i32;
                    for (i3, &tap) in filter.iter().enumerate() {
                        let x = (ix4 + i2 - 3 + i3 as i64).clamp(0, last_x) as usize;
                        let sample: i32 = reference.get(x, y).into();
                        s += i32::from(tap) * sample;
                    }
                    *out = round2(s, rounding.round0);
                }
            }
            for i1 in -4i64..4.min(g.h as i64 - i8 as i64 * 8 - 4) {
                for i2 in -4i64..4.min(g.w as i64 - j8 as i64 * 8 - 4) {
                    let filter = taps(sy4 + shear.gamma * i2 + shear.delta * i1);
                    let mut s = 0i32;
                    for (i3, &tap) in filter.iter().enumerate() {
                        let row = at(&intermediate, (i1 + i3 as i64 + 4) as usize);
                        s += i32::from(tap) * at(&row, (i2 + 4) as usize);
                    }
                    let to = (i8 * 8 + (i1 + 4) as usize) * g.w + j8 * 8 + (i2 + 4) as usize;
                    if let Some(slot) = pred.get_mut(to) {
                        *slot = (round2(s, rounding.round1) - rounding.bias) as i16;
                    }
                }
            }
        }
    }
}

#[test]
fn a_warped_block_is_the_one_the_specification_lists() {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut below = |n: i32| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as i32
    };
    let mut reference = Plane::new(80, 64, 0, &Limits::default()).unwrap();
    let (mut warped, mut outside) = (0, 0);
    for case in 0..600 {
        // Samples of 10 bits, or only the least and the most, for the largest sums.
        for s in &mut reference.data {
            *s = match case % 3 {
                0 => 1023 * below(2) as u16,
                _ => below(1024) as u16,
            };
        }
        let mut near = |one: i32, by: i32| one + below(2 * by + 1) - by;
        let one = 1 << PREC_BITS;
        let params = [
            near(0, 40 << PREC_BITS),
            near(0, 40 << PREC_BITS),
            near(one, 6000),
            near(0, 6000),
            near(0, 6000),
            near(one, 6000),
        ];
        let sub = below(2) as usize;
        let g = Geometry {
            x: 8 * below(8) as usize,
            y: 8 * below(6) as usize,
            w: 8 << below(3),
            h: 8 << below(3),
            sub_x: sub,
            sub_y: sub,
            last_x: 40 + below(40) as usize,
            last_y: 30 + below(34) as usize,
        };
        let Some(warp) = Warp::of(params) else {
            continue;
        };
        warped += 1;
        outside += usize::from(warp.centre(&g, 0, 0).0 < 7 << PREC_BITS);
        let rounding = Rounding::new(below(2) == 0);
        let [mut got, mut want] = [(); 2].map(|()| vec![0; g.w * g.h]);
        block_warp(reference.lines(), &g, &warp, rounding, &mut got);
        block_warp_listed(reference.lines(), &g, &warp, rounding, &mut want);
        assert!(got == want, "case {case}: {g:?} {warp:?}");
    }
    assert!(warped > 200 && outside > 20, "{warped} {outside}");
}
