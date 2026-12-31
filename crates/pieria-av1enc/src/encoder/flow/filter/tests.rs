use super::super::strips;
use super::FilterRows;
use crate::cdef::Choices;
use crate::cdef::choose::set_by_quantizer;
use crate::deblock::{Area, by_quantizer};
use crate::ec::tests::Lcg;
use crate::frame::{Block, Grid, SB4};
use crate::plane::Plane;
use crate::tools::Filters;
use crate::{cdef, deblock};

/// Planes of whole superblocks for a frame of `a`: flat blocks under a little noise, which
/// both filters change.
fn planes(a: Area, rng: &mut Lcg) -> [Plane; 3] {
    let (w, h) = (a.mi_cols.div_ceil(SB4) * 64, a.mi_rows.div_ceil(SB4) * 64);
    let scale = 1u32 << (a.bit_depth - 8);
    std::array::from_fn(|plane| {
        let sub = usize::from(plane > 0);
        let mut p = Plane::new(w >> sub, h >> sub, 0);
        for y in 0..h >> sub {
            for x in 0..w >> sub {
                let flat = 100 + 9 * ((x / 8 + 3 * (y / 8)) % 4) as u32;
                p.set(x, y, ((flat + rng.below(5)) * scale) as u16);
            }
        }
        p
    })
}

/// The squares of `n` 4 × 4 blocks at `r`, `c` split at random down to 8 × 8, a third of the
/// blocks skipped.
fn split(g: &mut Grid, a: Area, (r, c, n): (usize, usize, usize), rng: &mut Lcg) {
    if r >= a.mi_rows || c >= a.mi_cols {
        return;
    }
    let past = r + n > a.mi_rows || c + n > a.mi_cols;
    if n > 2 && (past || rng.below(3) > 0) {
        for i in 0..4 {
            let half = n / 2;
            split(g, a, (r + i / 2 * half, c + i % 2 * half, half), rng);
        }
        return;
    }
    g.store(&Block {
        r,
        c,
        bsl: n.ilog2(),
        skip: rng.below(3) == 0,
        ..Block::default()
    });
}

fn grid(a: Area, rng: &mut Lcg) -> Grid {
    let mut g = Grid::new(a.mi_cols, a.mi_rows);
    for r in (0..a.mi_rows).step_by(SB4) {
        for c in (0..a.mi_cols).step_by(SB4) {
            split(&mut g, a, (r, c, SB4), rng);
        }
    }
    g
}

/// The samples of `a`'s visible part.
fn visible(planes: &[Plane; 3], a: Area) -> Vec<u16> {
    let mut out = Vec::new();
    for (plane, p) in planes.iter().enumerate() {
        let sub = usize::from(plane > 0);
        for y in 0..a.height.div_ceil(1 << sub) {
            out.extend_from_slice(p.row(0, y, a.width.div_ceil(1 << sub)));
        }
    }
    out
}

#[test]
fn rows_filtered_in_place_in_any_order_give_the_whole_frames_filters() {
    // Heights that end at a superblock row's end, one 8 × 8 row into one, and short of one.
    for (seed, (width, height)) in [(136, 256), (200, 200), (64, 250), (72, 40)]
        .into_iter()
        .enumerate()
    {
        for (bit_depth, qindex) in [(8, 120), (10, 200)] {
            for (deblocks, cdefs) in [(true, true), (true, false), (false, true)] {
                let mut rng = Lcg(seed as u64 + 1);
                let area = Area {
                    width,
                    height,
                    mi_cols: 2 * width.div_ceil(8),
                    mi_rows: 2 * height.div_ceil(8),
                    bit_depth,
                };
                let before = planes(area, &mut rng);
                let grid = grid(area, &mut rng);
                let (rows, cols) = (area.mi_rows.div_ceil(SB4), area.mi_cols.div_ceil(SB4));
                let mut filters = Filters::default();
                if deblocks {
                    filters.lf = by_quantizer(qindex);
                }
                let choices = Choices {
                    cols,
                    idx: vec![0; cols * rows],
                };
                let set = set_by_quantizer(qindex);
                let mut whole = before.clone();
                deblock::apply(&mut whole, &grid, area, filters.lf);
                if cdefs {
                    whole = cdef::apply(&whole, &grid, area, &set, &choices);
                    filters.cdef = Some((set, choices));
                }
                assert!(visible(&whole, area) != visible(&before, area));
                let forward: Vec<usize> = (0..rows).collect();
                let backward = forward.iter().rev().copied().collect();
                let odd_first = [1, 0].map(|odd| forward.iter().filter(move |&k| k % 2 == odd));
                let odd_first = odd_first.into_iter().flatten().copied().collect();
                for order in [forward.clone(), backward, odd_first] {
                    let mut ours = before.clone();
                    let by_rows = FilterRows::new(area, &filters).unwrap();
                    let strips = strips(&mut ours);
                    for &k in &order {
                        let part = by_rows.reads(k);
                        let mut near = Grid::of_tile(area.mi_cols, area.mi_rows, part);
                        near.merge(&grid, part.row_start);
                        by_rows.filter(k, &near, &strips).unwrap();
                    }
                    drop(strips);
                    assert!(
                        visible(&ours, area) == visible(&whole, area),
                        "{width}x{height} at {bit_depth} bits, {deblocks} {cdefs}, {order:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_frame_without_filters_has_no_rows_to_filter() {
    let area = Area {
        width: 64,
        height: 64,
        mi_cols: 16,
        mi_rows: 16,
        bit_depth: 8,
    };
    assert!(FilterRows::new(area, &Filters::default()).is_none());
}
