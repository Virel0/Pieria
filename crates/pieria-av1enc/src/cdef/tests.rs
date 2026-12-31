use super::{
    At, Cdef, Choices, apply, choose, chroma_strengths, constrain, direction, filter,
    luma_strengths,
};
use crate::deblock::Area;
use crate::ec::tests::Lcg;
use crate::frame::{Block, FrameState, Grid};
use crate::plane::Plane;

fn area(w: usize, h: usize, bit_depth: u8) -> Area {
    Area {
        width: w,
        height: h,
        mi_cols: 2 * w.div_ceil(8),
        mi_rows: 2 * h.div_ceil(8),
        bit_depth,
    }
}

fn samples(p: &Plane) -> Vec<i32> {
    (0..64)
        .flat_map(|y| (0..64).map(move |x| (x, y)))
        .map(|(x, y)| p.at(x, y))
        .collect()
}

/// A 64 × 64 plane of `f( x, y )`.
fn plane(mut f: impl FnMut(usize, usize) -> i32) -> Plane {
    let mut p = Plane::new(64, 64, 0);
    for y in 0..64 {
        for x in 0..64 {
            p.set(x, y, f(x, y) as u16);
        }
    }
    p
}

/// A grid of 8 × 8 blocks, each skipped or not as `skip` says.
fn grid(cols: usize, rows: usize, mut skip: impl FnMut(usize, usize) -> bool) -> Grid {
    let mut g = Grid::new(cols, rows);
    for r in (0..rows).step_by(2) {
        for c in (0..cols).step_by(2) {
            g.store(&Block {
                r,
                c,
                bsl: 1,
                skip: skip(r, c),
                ..Block::default()
            });
        }
    }
    g
}

#[test]
fn constrain_keeps_the_sign_and_never_passes_the_difference_or_threshold() {
    let mut rng = Lcg(5);
    for _ in 0..20_000 {
        let diff = (rng.next() % 2048) as i32 - 1024;
        let threshold = (rng.next() % 64) as i32;
        let damping = 3 + (rng.next() % 6) as i32;
        let v = constrain(diff, threshold, damping);
        if threshold == 0 {
            assert_eq!(v, 0);
        }
        assert!(v.abs() <= diff.abs() && v.abs() <= threshold);
        assert!(v == 0 || v.signum() == diff.signum());
    }
}

#[test]
fn stripes_give_their_direction() {
    // Lines of equal samples along a direction: 2 for rows, 6 for columns, 0 where x + y is
    // constant and 4 where x - y is.
    type Line = fn(usize, usize) -> usize;
    let cases: [(usize, Line); 4] = [
        (2, |_, y| y),
        (6, |x, _| x),
        (0, |x, y| x + y),
        (4, |x, y| x + 64 - y),
    ];
    for (dir, line) in cases {
        for bit_depth in [8, 10] {
            let p = plane(|x, y| {
                let v = if line(x, y) % 3 == 0 { 200 } else { 60 };
                v << (bit_depth - 8)
            });
            let b = direction(&p, 8, 16, bit_depth);
            assert_eq!(b.dir, dir, "{bit_depth}");
            assert!(b.var > 0);
        }
    }
    let flat = plane(|_, _| 90);
    assert_eq!(direction(&flat, 0, 0, 8).var, 0);
}

#[test]
fn filtered_samples_stay_between_those_they_were_filtered_with() {
    // Each output lies between the least and greatest of the sample and the taps it read, so
    // between the plane's least and greatest; a flat plane, or strengths of 0, change nothing.
    let mut rng = Lcg(9);
    let a = area(64, 64, 10);
    for case in 0..200 {
        let input = plane(|_, _| (rng.next() % 1024) as i32);
        let y = (
            (rng.next() % 16) as u8,
            [0, 1, 2, 4][rng.next() as usize % 4],
        );
        let damping = 3 + (rng.next() % 4) as u8;
        let b = direction(&input, 24, 24, 10);
        let f = if case % 2 == 0 {
            luma_strengths(y, b.dir, b.var, damping, 10)
        } else {
            chroma_strengths(y, b.dir, damping, 10)
        };
        let plane_index = case % 2;
        let at = At {
            r: 6,
            c: 6,
            area: a,
        };
        let mut out = input.clone();
        filter(&input, &mut out, plane_index, at, f);
        assert!(samples(&out).iter().all(|&v| (0..1024).contains(&v)));
        let flat = plane(|_, _| 700);
        let mut same = flat.clone();
        filter(&flat, &mut same, plane_index, at, f);
        assert_eq!(samples(&same), samples(&flat));
        let mut unchanged = input.clone();
        let none = luma_strengths((0, 0), b.dir, b.var, damping, 10);
        filter(&input, &mut unchanged, 0, at, none);
        assert_eq!(samples(&unchanged), samples(&input), "case {case}");
    }
}

#[test]
fn skipped_blocks_and_blocks_without_a_set_are_left_alone() {
    let mut rng = Lcg(2);
    let a = area(128, 64, 8);
    // The left 64 × 64 block has a set; in it, 8 × 8 blocks in even block columns are skipped.
    let g = grid(a.mi_cols, a.mi_rows, |_, c| c % 4 == 0);
    let noisy: [Plane; 3] = std::array::from_fn(|p| {
        let (w, h) = if p == 0 { (128, 64) } else { (64, 32) };
        let mut plane = Plane::new(w, h, 0);
        for y in 0..h {
            for x in 0..w {
                plane.set(x, y, (rng.next() % 256) as u16);
            }
        }
        plane
    });
    let cdef = Cdef {
        y: [(15, 4); 8],
        uv: [(15, 4); 8],
        ..Cdef::default()
    };
    let choices = Choices {
        cols: 2,
        idx: vec![0, -1],
    };
    let out = apply(&noisy, &g, a, &cdef, &choices);
    let mut changed = false;
    for y in 0..64 {
        for x in 0..128 {
            let same = out[0].at(x, y) == noisy[0].at(x, y);
            if x >= 64 || (x / 8) % 2 == 0 {
                assert!(same, "{x} {y}");
            }
            changed |= !same;
        }
    }
    assert!(changed);
}

#[test]
fn blocks_filter_alike_in_any_order() {
    // Every block reads the deblocked frame only, so filtering in reverse order changes
    // nothing.
    let mut rng = Lcg(4);
    let a = area(100, 60, 8);
    let input = plane(|x, y| ((x * 7 + y * 13) % 50) as i32 + (rng.next() % 20) as i32);
    let f = luma_strengths((9, 2), 3, 500, 4, 8);
    let mut forward = input.clone();
    let mut backward = input.clone();
    let blocks: Vec<(usize, usize)> = (0..a.mi_rows.min(16))
        .step_by(2)
        .flat_map(|r| (0..16).step_by(2).map(move |c| (r, c)))
        .collect();
    for &(r, c) in &blocks {
        filter(&input, &mut forward, 0, At { r, c, area: a }, f);
    }
    for &(r, c) in blocks.iter().rev() {
        filter(&input, &mut backward, 0, At { r, c, area: a }, f);
    }
    assert_eq!(samples(&forward), samples(&backward));
}

#[test]
fn the_chosen_strengths_never_add_error() {
    // The first set chosen is the one with least error, and more sets are taken only when
    // they cost fewer bits than the error they save: the filtered frame, its three planes
    // together, is never further from the source than the unfiltered one.
    let mut rng = Lcg(21);
    for case in 0..12 {
        let (w, h) = (
            16 + rng.next() as usize % 120,
            16 + rng.next() as usize % 100,
        );
        let bit_depth = if case % 2 == 0 { 8 } else { 10 };
        let max = (1u32 << bit_depth) - 1;
        let (pw, ph) = (w.div_ceil(64) * 64, h.div_ceil(64) * 64);
        let mut source: [Plane; 3] = Default::default();
        let mut recon: [Plane; 3] = Default::default();
        for p in 0..3 {
            let sub = usize::from(p > 0);
            let (sw, sh) = (pw >> sub, ph >> sub);
            let mut s = Plane::new(sw, sh, 0);
            let mut r = Plane::new(sw, sh, 0);
            for y in 0..sh {
                for x in 0..sw {
                    let v = ((x * 5 + y * 3) % 97) as u32 * max / 96;
                    s.set(x, y, v as u16);
                    let noise = (rng.next() % 31) as i64 - 15;
                    r.set(x, y, (i64::from(v) + noise).clamp(0, i64::from(max)) as u16);
                }
            }
            source[p] = s;
            recon[p] = r;
        }
        let mi_cols = 2 * w.div_ceil(8);
        let mi_rows = 2 * h.div_ceil(8);
        let frame = FrameState {
            bit_depth,
            qindex: (rng.next() % 255) as u8 + 1,
            width: w,
            height: h,
            mi_cols,
            mi_rows,
            source,
            recon,
            grid: grid(mi_cols, mi_rows, |_, _| rng.next().is_multiple_of(4)),
        };
        let (cdef, choices) = choose(&frame);
        let out = apply(&frame.recon, &frame.grid, Area::of(&frame), &cdef, &choices);
        let (mut before, mut after) = (0, 0);
        for (p, filtered) in out.iter().enumerate() {
            let size = frame.visible(p);
            before += crate::deblock::error(&frame.recon[p], &frame.source[p], size);
            after += crate::deblock::error(filtered, &frame.source[p], size);
        }
        assert!(after <= before, "case {case}: {after} vs {before}");
    }
}

#[test]
fn a_row_at_a_time_finds_the_direction_a_sample_at_a_time_does() {
    let mut state = 3u32;
    for bit_depth in [8u8, 10] {
        for spread in [1u32, 4, 40, 1 << bit_depth] {
            // 24 columns of 20 rows: blocks inside, and past the right and bottom edges.
            let mut p = Plane::new(24, 20, 0);
            for y in 0..20 {
                for x in 0..24 {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let wave = (x as u32 * 3 + y as u32 * 5) % spread;
                    let s = (wave + (state >> 9) % spread).min((1 << bit_depth) - 1);
                    p.set(x, y, s as u16);
                }
            }
            for (x0, y0) in [(0, 0), (8, 8), (13, 5), (16, 12), (20, 8), (8, 16), (24, 0)] {
                let plain = super::direction_plain(&p, x0, y0, bit_depth);
                assert_eq!(
                    direction(&p, x0, y0, bit_depth),
                    plain,
                    "{x0} {y0} {spread}"
                );
            }
        }
        // The largest sums: a block of the largest samples, and of the least.
        let full = Plane::new(8, 8, (1 << bit_depth) - 1);
        assert_eq!(
            direction(&full, 0, 0, bit_depth),
            super::direction_plain(&full, 0, 0, bit_depth)
        );
        let none = Plane::new(8, 8, 0);
        assert_eq!(
            direction(&none, 0, 0, bit_depth),
            super::direction_plain(&none, 0, 0, bit_depth)
        );
    }
}

#[test]
fn blocks_at_the_frames_edges_filter_in_registers_as_sample_by_sample() {
    use super::filter_with;
    use super::inside::filter_inside;
    let mut state = 5u32;
    let mut next = move |below: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 10) % below
    };
    for bit_depth in [8u8, 10] {
        // A frame of 24 × 16 in planes extended to a superblock: every luma block of it
        // lies at an edge but the middle one of the top and bottom rows' neighbours.
        let a = area(24, 16, bit_depth);
        let mut planes = [Plane::new(64, 64, 0), Plane::new(32, 32, 0)];
        for p in &mut planes {
            for y in 0..p.rows() {
                for x in 0..p.width() {
                    p.set(x, y, next(1 << bit_depth) as u16);
                }
            }
        }
        for round in 0..60 {
            let strengths = ((next(16)) as u8, [0, 1, 2, 4][next(4) as usize]);
            let damping = 3 + next(4) as u8;
            for (plane, input) in planes.iter().enumerate() {
                for (r, c) in [(0, 0), (0, 2), (0, 4), (2, 0), (2, 2), (2, 4)] {
                    let b = direction(&planes[0], c * 4, r * 4, bit_depth);
                    let f = match plane {
                        0 => luma_strengths(strengths, b.dir, b.var, damping, bit_depth),
                        _ => chroma_strengths(strengths, b.dir, damping, bit_depth),
                    };
                    let at = At { r, c, area: a };
                    let (mut plain, mut quick) = (input.clone(), input.clone());
                    filter_with(input, plane, at, f, |x, y, v| plain.set(x, y, v as u16));
                    assert!(filter_inside(input, &mut quick, plane, at, f));
                    assert_eq!(samples(&quick), samples(&plain), "{round} {plane} {r} {c}");
                }
            }
        }
    }
}
