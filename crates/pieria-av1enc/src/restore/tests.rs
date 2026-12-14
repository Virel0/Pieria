use super::{
    Restoration, Unit, apply, choose, filter_piece, kind, pieces, plane_size, units_across,
    units_of_superblock,
};
use crate::deblock::Area;
use crate::ec::tests::Lcg;
use crate::frame::{Decoded, FrameState, Grid};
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

/// A plane of `w` × `h` padded to whole superblocks, of `f( x, y )`.
fn plane(w: usize, h: usize, mut f: impl FnMut(usize, usize) -> i32) -> Plane {
    let (pw, ph) = (w.div_ceil(64) * 64, h.div_ceil(64) * 64);
    let mut p = Plane::new(pw, ph, 0);
    for y in 0..ph {
        for x in 0..pw {
            p.set(x, y, f(x, y) as u16);
        }
    }
    p
}

fn random_size(rng: &mut Lcg) -> (usize, usize) {
    (1 + rng.below(330) as usize, 1 + rng.below(300) as usize)
}

#[test]
fn superblocks_code_every_unit_once() {
    let mut rng = Lcg(13);
    for _ in 0..300 {
        let (w, h) = random_size(&mut rng);
        let a = area(w, h, 8);
        for plane in 0..3 {
            for size in [32, 64, 128, 256] {
                let (cols, rows) = units_across(size, a, plane);
                let mut seen = vec![0; cols * rows];
                for r in (0..a.mi_rows).step_by(16) {
                    for c in (0..a.mi_cols).step_by(16) {
                        for (row, col) in units_of_superblock(size, a, plane, r, c) {
                            seen[row * cols + col] += 1;
                        }
                    }
                }
                assert!(
                    seen.iter().all(|&n| n == 1),
                    "{w}x{h} plane {plane} size {size}"
                );
            }
        }
    }
}

#[test]
fn pieces_cover_every_visible_sample_once() {
    let mut rng = Lcg(14);
    for _ in 0..100 {
        let (w, h) = random_size(&mut rng);
        let a = area(w, h, 8);
        for plane in 0..3 {
            let (pw, ph) = plane_size(a, plane);
            let flat = plane_of(a, plane, 0);
            for size in [32, 64, 128] {
                let mut seen = vec![0; pw * ph];
                for unit in pieces(&flat, &flat, a, plane, size) {
                    for p in unit {
                        // Inside one stripe: 64 luma rows, offset 8 up.
                        let sub = usize::from(plane > 0);
                        assert_eq!(
                            (p.y0 + (8 >> sub)) / (64 >> sub),
                            (p.y1 - 1 + (8 >> sub)) / (64 >> sub)
                        );
                        for y in p.y0..p.y1 {
                            for x in p.x0..p.x1 {
                                seen[y * pw + x] += 1;
                            }
                        }
                    }
                }
                assert!(
                    seen.iter().all(|&n| n == 1),
                    "{w}x{h} plane {plane} size {size}"
                );
            }
        }
    }
}

fn plane_of(a: Area, index: usize, fill: i32) -> Plane {
    let sub = usize::from(index > 0);
    plane(a.width >> sub, a.height >> sub, |_, _| fill)
}

#[test]
fn rows_past_the_stripe_come_from_the_deblocked_frame() {
    // 7.17.6: inside the stripe, CDEF's output; up to 2 rows above or below it, the deblocked
    // frame; a third row repeats the second; nothing past the frame's edges.
    let a = area(100, 200, 8);
    let deblocked = plane(100, 200, |x, y| (x + 2 * y) as i32 % 200);
    let cdef = plane(100, 200, |x, y| 200 + (x + y) as i32 % 50);
    let units = pieces(&deblocked, &cdef, a, 0, 64);
    // The second stripe, rows 56 to 119, of the first unit column.
    let piece = units
        .iter()
        .flatten()
        .find(|p| p.y0 == 56 && p.x0 == 0)
        .unwrap();
    assert_eq!(piece.at(3, 0), cdef.at(3, 56));
    assert_eq!(piece.at(3, 63), cdef.at(3, 119));
    assert_eq!(piece.at(3, -1), deblocked.at(3, 55));
    assert_eq!(piece.at(3, -2), deblocked.at(3, 54));
    assert_eq!(piece.at(3, -3), deblocked.at(3, 54));
    assert_eq!(piece.at(3, 64), deblocked.at(3, 120));
    assert_eq!(piece.at(3, 66), deblocked.at(3, 121));
    assert_eq!(piece.at(-3, 5), cdef.at(0, 61));
}

#[test]
fn filters_of_no_change_change_nothing_and_outputs_stay_in_range() {
    // Wiener coefficients of 0 leave the samples as they are (unit gain); any coefficients
    // and self guided sets keep samples within the bit depth.
    let mut rng = Lcg(15);
    for case in 0..60 {
        let bit_depth = if case % 2 == 0 { 8 } else { 10 };
        let max = (1i32 << bit_depth) - 1;
        let (w, h) = random_size(&mut rng);
        let a = area(w, h, bit_depth);
        let p = plane(w, h, |_, _| rng.below(max as u32 + 1) as i32);
        let q = plane(w, h, |_, _| rng.below(max as u32 + 1) as i32);
        for unit in pieces(&p, &q, a, 0, 64).iter().flatten() {
            let none = filter_piece(unit, Unit::None, bit_depth);
            assert_eq!(
                filter_piece(unit, Unit::Wiener([[0; 3]; 2]), bit_depth),
                none
            );
            let coeffs = [[-5, -23, 46], [10, 8, -17]];
            let wiener = filter_piece(unit, Unit::Wiener(coeffs), bit_depth);
            let set = rng.below(16) as usize;
            let sgr = filter_piece(
                unit,
                Unit::Sgr {
                    set,
                    xqd: [-96, 95],
                },
                bit_depth,
            );
            for v in wiener.iter().chain(&sgr) {
                assert!((0..=max).contains(v), "case {case}: {v}");
            }
        }
    }
}

/// A frame of `w` × `h` whose reconstruction is its source with noise added.
fn noisy_frame(rng: &mut Lcg, w: usize, h: usize, bit_depth: u8) -> FrameState {
    let max = (1i32 << bit_depth) - 1;
    let mut source: [Plane; 3] = Default::default();
    let mut recon: [Plane; 3] = Default::default();
    for p in 0..3 {
        let sub = usize::from(p > 0);
        let smooth = |x: usize, y: usize| ((x * 3 + y * 2 + 40 * p) % 180) as i32 * max / 255;
        source[p] = plane(w >> sub, h >> sub, smooth);
        recon[p] = plane(w >> sub, h >> sub, |x, y| {
            (smooth(x, y) + rng.below(21) as i32 - 10).clamp(0, max)
        });
    }
    let mi_cols = 2 * w.div_ceil(8);
    let mi_rows = 2 * h.div_ceil(8);
    FrameState {
        bit_depth,
        qindex: 120,
        width: w,
        height: h,
        mi_cols,
        mi_rows,
        source,
        recon,
        grid: Grid::new(mi_cols, mi_rows),
        decoded: Decoded::default(),
    }
}

#[test]
fn restoration_never_takes_a_plane_further_from_its_source() {
    // Each plane's type is chosen by error plus the multiplier times bits, against no
    // restoration at no bits: the restored plane is never further from the source. On noise
    // over a smooth picture, the filters bring luma nearer.
    let mut rng = Lcg(16);
    for case in 0..6 {
        let bit_depth = if case % 2 == 0 { 8 } else { 10 };
        let (w, h) = (40 + rng.below(160) as usize, 40 + rng.below(140) as usize);
        let frame = noisy_frame(&mut rng, w, h, bit_depth);
        let lr = choose(&frame, &frame.recon, &frame.recon);
        let out = apply(&frame.recon, &frame.recon, Area::of(&frame), &lr);
        for (p, restored) in out.iter().enumerate() {
            let size = frame.visible(p);
            let before = crate::deblock::error(&frame.recon[p], &frame.source[p], size);
            let after = crate::deblock::error(restored, &frame.source[p], size);
            assert!(
                after <= before,
                "case {case} plane {p}: {after} vs {before}"
            );
            if p == 0 {
                assert_ne!(lr.kind[0], kind::NONE);
                assert!(after < before);
            }
        }
    }
}

#[test]
fn a_frame_without_restoration_is_cdef_s_output() {
    let mut rng = Lcg(17);
    let frame = noisy_frame(&mut rng, 70, 50, 8);
    let cdef = frame.source.clone();
    let out = apply(&frame.recon, &cdef, Area::of(&frame), &Restoration::none());
    for p in 0..3 {
        let size = frame.visible(p);
        assert_eq!(crate::deblock::error(&out[p], &cdef[p], size), 0);
    }
}

#[test]
fn the_wiener_estimate_finds_a_filter_that_made_the_source() {
    // A source made by filtering the reconstruction with known coefficients: the estimate
    // comes within one step of each, and its result nearly matches.
    let mut rng = Lcg(18);
    let (w, h) = (64, 64);
    let a = area(w, h, 8);
    let recon = plane(w, h, |x, y| {
        ((x * 7 + y * 5) % 60) as i32 + rng.below(120) as i32
    });
    let coeffs = [[3, -7, 15], [-2, 5, 20]];
    let units = pieces(&recon, &recon, a, 0, 64);
    let mut source = recon.clone();
    for p in &units[0] {
        let out = filter_piece(p, Unit::Wiener(coeffs), 8);
        for (i, line) in out.chunks(w).enumerate() {
            for (j, &v) in line.iter().enumerate() {
                source.set(p.x0 + j, p.y0 + i, v as u16);
            }
        }
    }
    let estimate = super::wiener::estimate(&units[0], &source, false);
    for (e, c) in estimate.iter().flatten().zip(coeffs.iter().flatten()) {
        assert!((e - c).abs() <= 1, "{estimate:?}");
    }
}
