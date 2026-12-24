//! The block inter prediction process as the specification lists it, both filters over every
//! block with every position clamped, beside the one that leaves out what changes nothing:
//! both must give the same samples.

use pieria_core::Limits;

use super::*;
use crate::plane::Plane;

/// The block inter prediction process (7.11.3.4): `pred`, `g.w` samples a row, takes the
/// block from `reference` at `at`, through the filters `filters` (vertical, horizontal).
fn block_inter_listed(
    reference: &Plane,
    g: &Geometry,
    at: &Scaled,
    filters: [u8; 2],
    rounding: Rounding,
    work: &mut Vec<i32>,
    pred: &mut [i32],
) {
    let (w, h) = (g.w, g.h);
    let rows = ((((h as i64 - 1) * at.step_y + (1 << SCALE_SUBPEL_BITS) - 1) >> SCALE_SUBPEL_BITS)
        + 8)
    .clamp(8, 2 * MAX_SIDE as i64 + 16) as usize;
    work.clear();
    work.resize(rows * w, 0);
    let horizontal = filter_index(crate::util::at(&filters, 1), w);
    let last_y = g.last_y as i64;
    for (r, row) in work.chunks_exact_mut(w).enumerate() {
        let y = ((at.start_y >> 10) + r as i64 - 3).clamp(0, last_y) as usize;
        filter_row(
            reference.row(0, y, reference.width),
            g,
            at,
            horizontal,
            rounding,
            row,
        );
    }
    let vertical = filter_index(crate::util::at(&filters, 0), h);
    for (r, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
        let p = (at.start_y & 1023) + at.step_y * r as i64;
        let first = (p >> 10) as usize;
        // Tap by tap over whole rows, which the compiler turns into vector code.
        row.fill(0);
        for (t, &tap) in taps(vertical, p).iter().enumerate() {
            let line = work
                .get((first + t) * w..(first + t + 1) * w)
                .unwrap_or_default();
            for (out, &v) in row.iter_mut().zip(line) {
                *out += i32::from(tap) * v;
            }
        }
        for out in row.iter_mut() {
            *out = round2(*out, rounding.round1);
        }
    }
}

/// The horizontal filter over one row of a block: `row` from `line`, the reference's line.
fn filter_row(
    line: &[u16],
    g: &Geometry,
    at: &Scaled,
    horizontal: usize,
    rounding: Rounding,
    row: &mut [i32],
) {
    let last_x = g.last_x as i64;
    let first = (at.start_x >> 10) - 3;
    // A block at the reference's own scale that lies inside it: every sample takes the same
    // taps from the samples beside it, so the row is filtered tap by tap.
    let inside = at.step_x == 1 << 10 && first >= 0 && first + row.len() as i64 + 6 <= last_x;
    if inside && let Some(window) = line.get(first as usize..first as usize + row.len() + 7) {
        row.fill(0);
        for (t, &tap) in taps(horizontal, at.start_x).iter().enumerate() {
            for (out, &s) in row.iter_mut().zip(window.get(t..).unwrap_or_default()) {
                *out += i32::from(tap) * i32::from(s);
            }
        }
        for out in row.iter_mut() {
            *out = round2(*out, rounding.round0);
        }
        return;
    }
    for (c, out) in row.iter_mut().enumerate() {
        let p = at.start_x + at.step_x * c as i64;
        let mut s = 0i32;
        for (t, &tap) in taps(horizontal, p).iter().enumerate() {
            let x = ((p >> 10) + t as i64 - 3).clamp(0, last_x) as usize;
            s += i32::from(tap) * i32::from(crate::util::at(line, x));
        }
        *out = round2(s, rounding.round0);
    }
}

/// The block inter prediction process, both ways.
pub(super) fn block_inter(
    reference: &Plane,
    g: &Geometry,
    at: &Scaled,
    filters: [u8; 2],
    rounding: Rounding,
    work: &mut Vec<i32>,
    pred: &mut [i32],
) {
    block_inter_listed(reference, g, at, filters, rounding, work, pred);
    let mut got = vec![0i16; g.w * g.h];
    predict_block(
        reference,
        g,
        at,
        filters,
        rounding,
        &mut Work::default(),
        &mut got,
    );
    let got: Vec<i32> = got.iter().map(|&v| i32::from(v) + rounding.bias).collect();
    assert_eq!(got, pred[..g.w * g.h], "{g:?} {at:?} {filters:?}");
}

#[test]
fn a_filter_at_a_whole_sample_is_its_middle_tap_and_others_have_their_zeros() {
    for filter in 0..6 {
        assert_eq!(taps(filter, 0), [0, 0, 0, 128, 0, 0, 0, 0]);
        let used = [1..7, 1..7, 0..8, 3..5, 2..6, 2..6][filter].clone();
        for position in 1..16 {
            let taps = taps(filter, position << 6);
            assert!((0..8).all(|k| used.contains(&k) || taps[k] == 0));
            // What the bias and the 16 bits between the filters count on.
            let sum = |up: bool| taps.iter().filter(|&&t| (t > 0) == up).sum::<i16>();
            assert!(sum(true) <= 184 && sum(false) >= -56);
        }
    }
}

#[test]
fn a_prediction_is_the_one_the_specification_lists() {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut below = |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n) as i64
    };
    let (mut work, mut pred) = (Vec::new(), vec![0; MAX_SIDE * MAX_SIDE]);
    for case in 0..3000 {
        let (w, h) = (2usize << below(7), 2usize << below(7));
        let size = [1 + below(140) as usize, 1 + below(140) as usize];
        // Extremes, which the bias must hold, or noise.
        let max = if below(2) == 0 { 255 } else { 1023 };
        let extremes = below(2) == 0;
        let mut reference = Plane::new(
            size[0].next_multiple_of(64),
            size[1].next_multiple_of(64),
            0,
            &Limits::default(),
        )
        .unwrap();
        for s in &mut reference.data {
            *s = if extremes {
                below(2) * max
            } else {
                below(max as u64 + 1)
            } as u16;
        }
        let g = Geometry {
            x: 0,
            y: 0,
            w,
            h,
            sub_x: 0,
            sub_y: 0,
            last_x: size[0] - 1,
            last_y: size[1] - 1,
        };
        // A whole sample often, and starts from well before the reference to well past it.
        let mut start = |last: usize| {
            let whole = below(last as u64 + 400) - 200;
            (whole << 10) + (below(16) * below(2)) * 64 + 32
        };
        let (start_x, start_y) = (start(g.last_x), start(g.last_y));
        let scaled = case % 8 == 0;
        let mut step = || if scaled { 512 + below(1537) } else { 1024 };
        let at = Scaled {
            start_x,
            start_y,
            step_x: step(),
            step_y: step(),
        };
        let filters = [below(4) as u8, below(4) as u8];
        let rounding = Rounding::new(below(2) == 0);
        block_inter(&reference, &g, &at, filters, rounding, &mut work, &mut pred);
    }
}
