use super::{Area, LoopFilter, apply, apply_on, choose, filter_edge, filter_plane};
use crate::ec::tests::Lcg;
use crate::frame::{Block, FrameState, Grid, Inter};
use crate::plane::Plane;

/// A grid of `cols` × `rows` 4 × 4 blocks tiled with random blocks of 8 × 8 to 64 × 64,
/// intra or inter, skipped or not.
fn random_grid(rng: &mut Lcg, cols: usize, rows: usize) -> Grid {
    let mut grid = Grid::new(cols, rows);
    for r in (0..rows).step_by(16) {
        for c in (0..cols).step_by(16) {
            fill(rng, &mut grid, r, c, 4);
        }
    }
    grid
}

fn fill(rng: &mut Lcg, grid: &mut Grid, r: usize, c: usize, bsl: u32) {
    let (cols, rows) = grid.dims();
    if r >= rows || c >= cols {
        return;
    }
    let half = 1 << (bsl - 1);
    let whole = r + half < rows && c + half < cols;
    if bsl > 1 && (!whole || rng.next().is_multiple_of(3)) {
        for (dr, dc) in [(0, 0), (0, half), (half, 0), (half, half)] {
            fill(rng, grid, r + dr, c + dc, bsl - 1);
        }
        return;
    }
    let inter = rng.next().is_multiple_of(2);
    grid.store(&Block {
        r,
        c,
        bsl,
        skip: rng.next().is_multiple_of(3),
        inter: inter.then(Inter::default),
        ..Block::default()
    });
}

fn random_plane(rng: &mut Lcg, w: usize, h: usize, max: u32, flat: u32) -> Plane {
    let mut p = Plane::new(w, h, 0);
    let base = rng.next() % (max + 1);
    for y in 0..h {
        for s in p.row_mut(0, y, w) {
            // Blocky content of small steps, which the filter acts on, with some noise.
            let v = base as i64 + i64::from(rng.next() % (2 * flat + 1)) - i64::from(flat);
            *s = v.clamp(0, i64::from(max)) as u16;
        }
    }
    p
}

fn area(w: usize, h: usize, bit_depth: u8) -> Area {
    Area {
        width: w,
        height: h,
        mi_cols: 2 * w.div_ceil(8),
        mi_rows: 2 * h.div_ceil(8),
        bit_depth,
    }
}

fn samples(p: &Plane, w: usize, h: usize) -> Vec<u16> {
    (0..h).flat_map(|y| p.row(0, y, w).to_vec()).collect()
}

#[test]
fn level_zero_and_flat_planes_change_nothing() {
    let mut rng = Lcg(7);
    for _ in 0..40 {
        let (w, h) = (1 + rng.next() as usize % 150, 1 + rng.next() as usize % 150);
        let a = area(w, h, 8);
        let grid = random_grid(&mut rng, a.mi_cols, a.mi_rows);
        let (pw, ph) = (w.div_ceil(64) * 64, h.div_ceil(64) * 64);
        let noisy = random_plane(&mut rng, pw, ph, 255, 20);
        let mut planes = [noisy.clone(), noisy.clone(), noisy.clone()];
        // Chroma levels without a luma level: no filtering at all.
        apply(
            &mut planes,
            &grid,
            a,
            LoopFilter {
                level: [0, 0, 63, 63],
                sharpness: 0,
            },
        );
        for p in &planes {
            assert_eq!(samples(p, pw, ph), samples(&noisy, pw, ph));
        }
        let flat = Plane::new(pw, ph, (rng.next() % 256) as u16);
        let mut planes = [flat.clone(), flat.clone(), flat.clone()];
        let level = 1 + (rng.next() % 63) as u8;
        let lf = LoopFilter {
            level: [level; 4],
            sharpness: (rng.next() % 8) as u8,
        };
        apply(&mut planes, &grid, a, lf);
        for p in &planes {
            assert_eq!(samples(p, pw, ph), samples(&flat, pw, ph));
        }
    }
}

#[test]
fn edges_filter_alike_in_any_order() {
    // 7.14.1's note: any order of the edges gives the same result, vertical ones first.
    let mut rng = Lcg(11);
    for case in 0..60 {
        let (w, h) = (1 + rng.next() as usize % 200, 1 + rng.next() as usize % 140);
        let bit_depth = if case % 2 == 0 { 8 } else { 10 };
        let max = (1u32 << bit_depth) - 1;
        let a = area(w, h, bit_depth);
        let grid = random_grid(&mut rng, a.mi_cols, a.mi_rows);
        let (pw, ph) = (w.div_ceil(64) * 64, h.div_ceil(64) * 64);
        let lf = LoopFilter {
            level: std::array::from_fn(|_| (rng.next() % 64) as u8),
            sharpness: (rng.next() % 8) as u8,
        };
        for plane in 0..3 {
            let sub = usize::from(plane > 0);
            let source = random_plane(&mut rng, pw >> sub, ph >> sub, max, 6 << (bit_depth - 8));
            let mut forward = source.clone();
            let mut backward = source.clone();
            for pass in 0..2 {
                filter_plane(&mut forward, plane, pass, &grid, a, lf);
                let mut edges = Vec::new();
                for row in (0..a.mi_rows).step_by(1 << sub) {
                    for col in (0..a.mi_cols).step_by(1 << sub) {
                        edges.push((row, col));
                    }
                }
                for &edge in edges.iter().rev() {
                    filter_edge(&mut backward, plane, pass, edge, &grid, a, lf);
                }
            }
            assert_eq!(
                samples(&forward, pw >> sub, ph >> sub),
                samples(&backward, pw >> sub, ph >> sub),
                "case {case}, plane {plane}"
            );
        }
    }
}

#[test]
fn only_samples_beside_edges_change_and_stay_in_range() {
    // Blocks of 8 × 8: luma edges every 8 samples, of which the filter changes at most 3
    // samples on the left and 3 on the right (the 8-sample filter), so columns 3 and 4 of
    // each block keep their values through the vertical pass, and so do the first 5 columns,
    // since the frame's left edge isn't filtered. Chroma edges come every 4 samples, with
    // 4-sample filters that change at most 2 samples a side: only the first 2 columns keep
    // theirs.
    let mut rng = Lcg(3);
    for case in 0..40 {
        let bit_depth = if case % 2 == 0 { 8 } else { 10 };
        let max = (1u32 << bit_depth) - 1;
        let (w, h) = (64, 64);
        let a = area(w, h, bit_depth);
        let mut grid = Grid::new(a.mi_cols, a.mi_rows);
        for r in (0..16).step_by(2) {
            for c in (0..16).step_by(2) {
                grid.store(&Block {
                    r,
                    c,
                    bsl: 1,
                    ..Block::default()
                });
            }
        }
        let lf = LoopFilter {
            level: [63; 4],
            sharpness: 0,
        };
        for plane in 0..2 {
            let sub = usize::from(plane > 0);
            let (pw, ph) = (w >> sub, h >> sub);
            let source = random_plane(&mut rng, pw, ph, max, max);
            let mut p = source.clone();
            filter_plane(&mut p, plane, 0, &grid, a, lf);
            for y in 0..ph {
                for x in 0..pw {
                    let keep = if plane == 0 {
                        x % 8 == 3 || x % 8 == 4 || x < 5
                    } else {
                        x < 2
                    };
                    if keep {
                        assert_eq!(p.at(x, y), source.at(x, y), "case {case} {plane} {x} {y}");
                    }
                    assert!(p.at(x, y) <= max as i32);
                }
            }
        }
    }
}

#[test]
fn a_small_step_between_large_blocks_becomes_a_ramp() {
    // Two 16 × 16 intra blocks of 100 and 103: flat on both sides, so the 16-sample luma
    // filter (13 taps) spreads the step over 12 samples, rising monotonically.
    let a = area(32, 16, 8);
    let mut grid = Grid::new(a.mi_cols, a.mi_rows);
    for c in [0, 4] {
        grid.store(&Block {
            r: 0,
            c,
            bsl: 2,
            ..Block::default()
        });
    }
    let mut p = Plane::new(64, 64, 100);
    for y in 0..16 {
        for s in p.row_mut(16, y, 16) {
            *s = 103;
        }
    }
    let lf = LoopFilter {
        level: [20, 20, 0, 0],
        sharpness: 0,
    };
    filter_plane(&mut p, 0, 0, &grid, a, lf);
    let row: Vec<i32> = (0..32).map(|x| p.at(x, 5)).collect();
    assert!(
        row.windows(2).all(|w| w[1] - w[0] <= 1 && w[0] <= w[1]),
        "{row:?}"
    );
    assert_eq!((row[9], row[22]), (100, 103), "{row:?}");
}

#[test]
fn neighbouring_edges_of_two_sizes_are_filtered_apart() {
    // The encoder's blocks lie at multiples of their size, so two chroma edges side by side
    // are always filtered at one size. Here 16 × 16 blocks start two 4 × 4 columns in,
    // after a column of 8 × 8 blocks: the horizontal chroma edge at row 4 is filtered over
    // 4 samples at column 0 and over 8 at column 2, and a pair must not take both at 4.
    let a = area(64, 32, 8);
    let mut grid = Grid::new(a.mi_cols, a.mi_rows);
    for r in [0, 4] {
        for c in [2, 6, 10] {
            grid.store(&Block {
                r,
                c,
                bsl: 2,
                ..Block::default()
            });
        }
    }
    for r in [0, 2, 4, 6] {
        for c in [0, 14] {
            grid.store(&Block {
                r,
                c,
                bsl: 1,
                ..Block::default()
            });
        }
    }
    let lf = LoopFilter {
        level: [20; 4],
        sharpness: 0,
    };
    let job = super::pass::Pass::new(1, 1, &grid, a, lf).unwrap();
    assert_eq!(job.find(4, 0).0, Some(4));
    assert_eq!(job.find(4, 2).0, Some(8));
    // Flat above and below a small step, which the 8-sample filter turns into a ramp and
    // the 4-sample one doesn't.
    let mut source = Plane::new(32, 16, 100);
    for y in 8..16 {
        source.row_mut(0, y, 32).fill(104);
    }
    let mut together = source.clone();
    filter_plane(&mut together, 1, 1, &grid, a, lf);
    let mut apart = source.clone();
    for row in (0..a.mi_rows).step_by(2) {
        for col in (0..a.mi_cols).step_by(2) {
            filter_edge(&mut apart, 1, 1, (row, col), &grid, a, lf);
        }
    }
    assert_eq!(samples(&together, 32, 16), samples(&apart, 32, 16));
    // The two sizes do filter differently here: the comparison can tell them apart.
    let column = |x: usize| (5..11).map(|y| together.at(x, y)).collect::<Vec<_>>();
    assert_ne!(column(1), column(5));
}

#[test]
fn chosen_levels_bring_a_blocky_picture_nearer_its_source() {
    // A smooth gradient coded as flat 8 × 8 blocks of its means: the levels chosen must
    // filter (a luma level above 0) and leave less squared error than none.
    let (w, h) = (64usize, 64usize);
    let mut source: [Plane; 3] = Default::default();
    let mut recon: [Plane; 3] = Default::default();
    for plane in 0..3 {
        let sub = usize::from(plane > 0);
        let (pw, ph) = (w >> sub, h >> sub);
        let mut s = Plane::new(pw, ph, 0);
        let mut r = Plane::new(pw, ph, 0);
        for y in 0..ph {
            for x in 0..pw {
                s.set(x, y, (40 + 2 * (x << sub) + (y << sub)) as u16);
            }
        }
        let side = 8 >> sub;
        for y in 0..ph {
            for x in 0..pw {
                let (bx, by) = (x / side * side, y / side * side);
                r.set(x, y, s.at(bx + side / 2, by + side / 2) as u16);
            }
        }
        source[plane] = s;
        recon[plane] = r;
    }
    let mut grid = Grid::new(16, 16);
    for r in (0..16).step_by(2) {
        for c in (0..16).step_by(2) {
            grid.store(&Block {
                r,
                c,
                bsl: 1,
                ..Block::default()
            });
        }
    }
    let frame = FrameState {
        bit_depth: 8,
        qindex: 120,
        width: w,
        height: h,
        mi_cols: 16,
        mi_rows: 16,
        source,
        recon,
        grid,
    };
    let lf = choose(&frame);
    assert!(lf.level[0] > 0 && lf.level[1] > 0, "{lf:?}");
    let before = super::error(&frame.recon[0], &frame.source[0], (w, h));
    let mut planes = frame.recon.clone();
    apply(&mut planes, &frame.grid, Area::of(&frame), lf);
    let after = super::error(&planes[0], &frame.source[0], (w, h));
    assert!(after < before, "{after} vs {before}");
}

#[test]
fn threads_filter_as_one_does() {
    // Frames from under one superblock to several each way, so bands of one superblock, of
    // many, and fewer bands than threads all occur.
    let mut rng = Lcg(23);
    for case in 0..40 {
        let (w, h) = (1 + rng.next() as usize % 330, 1 + rng.next() as usize % 200);
        let bit_depth = if case % 2 == 0 { 8 } else { 10 };
        let max = (1u32 << bit_depth) - 1;
        let a = area(w, h, bit_depth);
        let grid = random_grid(&mut rng, a.mi_cols, a.mi_rows);
        let (pw, ph) = (w.div_ceil(64) * 64, h.div_ceil(64) * 64);
        let lf = LoopFilter {
            level: std::array::from_fn(|_| 1 + (rng.next() % 63) as u8),
            sharpness: (rng.next() % 8) as u8,
        };
        let source: [Plane; 3] = std::array::from_fn(|plane| {
            let sub = usize::from(plane > 0);
            random_plane(&mut rng, pw >> sub, ph >> sub, max, 6 << (bit_depth - 8))
        });
        let mut one = source.clone();
        apply(&mut one, &grid, a, lf);
        for threads in [2, 3, 8, 40] {
            let mut several = source.clone();
            apply_on(&mut several, &grid, a, lf, threads);
            for (plane, (x, y)) in several.iter().zip(&one).enumerate() {
                let sub = usize::from(plane > 0);
                assert_eq!(
                    samples(x, pw >> sub, ph >> sub),
                    samples(y, pw >> sub, ph >> sub),
                    "case {case}, plane {plane}, {threads} threads"
                );
            }
        }
        // And the filter did change the picture, so the comparison isn't of two copies.
        if case == 0 {
            assert_ne!(samples(&one[0], pw, ph), samples(&source[0], pw, ph));
        }
    }
}

#[test]
fn the_live_preset_filters_chroma_half_as_strongly_again() {
    use super::{by_quantizer, levels_for};
    for qindex in 0..=255u8 {
        let plain = by_quantizer(qindex);
        assert_eq!(levels_for(qindex, false), plain);
        let live = levels_for(qindex, true);
        assert_eq!(live.level[..2], plain.level[..2]);
        let level = plain.level[2] * 3 / 2;
        assert_eq!(live.level[2..], [level.min(63); 2]);
        assert_eq!(live.sharpness, plain.sharpness);
    }
}
