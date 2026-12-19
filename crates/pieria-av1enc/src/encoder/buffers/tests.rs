use pieria_core::{Limits, Threads};

use super::{KEPT, Spare};
use crate::frame::Entry;
use crate::inter::{Reference, predict};
use crate::plane::Plane;
use crate::{Encoder, Gop, Picture, Preset, Settings, Tools};

/// A picture of `w` × `h` samples of 8 bits that no mode predicts well, from `seed`.
fn noise(w: usize, h: usize, seed: u32) -> [Vec<u16>; 3] {
    let mut x = seed;
    let mut plane = |n: usize| -> Vec<u16> {
        (0..n)
            .map(|i| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (((x >> 24) & 0x3f) as usize + (i % w) / 2 + 60) as u16
            })
            .collect()
    };
    let chroma = w.div_ceil(2) * h.div_ceil(2);
    [plane(w * h), plane(chroma), plane(chroma)]
}

fn picture(planes: &[Vec<u16>; 3]) -> Picture<'_> {
    let [y, u, v] = planes;
    Picture { y, u, v }
}

#[test]
fn kept_planes_come_back_and_other_sizes_are_made_new() {
    let spare = Spare::default();
    let first = spare.planes(128, 64);
    assert!(first[0].is(128, 64) && first[1].is(64, 32) && first[2].is(64, 32));
    let at = first.each_ref().map(|p| p.whole().unwrap().as_ptr());
    spare.keep(first);
    let again = spare.planes(128, 64);
    assert_eq!(again.each_ref().map(|p| p.whole().unwrap().as_ptr()), at);
    spare.keep(again);
    // Planes of another size are not those kept, which stay for a frame of theirs.
    let other = spare.planes(64, 64);
    assert!(other[0].is(64, 64) && other[1].is(32, 32));
    let kept = spare.planes(128, 64);
    assert_eq!(kept.each_ref().map(|p| p.whole().unwrap().as_ptr()), at);
    // A copy of the buffers is empty: two encoders never share a plane.
    spare.keep(kept);
    let copy = spare.clone();
    assert!(copy.0.lock().unwrap().planes.is_empty());
    assert_eq!(spare.0.lock().unwrap().planes.len(), 1);
}

#[test]
fn an_encoder_codes_a_picture_the_same_after_any_other() {
    // 200 × 120 fills neither its last superblocks nor its last 8 × 8 blocks, so the planes
    // hold samples past the picture, which nothing may read from the frame before.
    let settings = Settings {
        width: 200,
        height: 120,
        bit_depth: 8,
        quantizer: 120,
    };
    let (before, after) = (noise(200, 120, 1), noise(200, 120, 77));
    let cdef = Tools {
        cdef: true,
        deblock: true,
        ..Tools::NONE
    };
    for (tools, preset, threads) in [
        (cdef, Preset::new(5), 1),
        (cdef, Preset::new(5), 3),
        (Tools::ALL, Preset::new(4), 2),
        (Tools::NONE, Preset::new(5), 1),
    ] {
        let encoder = || {
            Encoder::new(settings, &Limits::default())
                .unwrap()
                .with_tools(tools)
                .with_preset(preset)
                .with_threads(Threads::new(threads))
        };
        let used = encoder();
        used.encode(&picture(&before)).unwrap();
        let second = used.encode(&picture(&after)).unwrap();
        assert_eq!(second, encoder().encode(&picture(&after)).unwrap());
        // And a sequence of key and inter frames, after another on the same encoder.
        let gop = || {
            Gop::new(settings, 2, &Limits::default())
                .unwrap()
                .with_tools(tools)
                .with_preset(preset)
                .with_threads(Threads::new(threads))
        };
        let (mut used, mut new) = (gop(), gop());
        for planes in [&before, &after] {
            used.encode(&picture(planes)).unwrap();
        }
        for planes in [&after, &before, &after] {
            let coded = used.encode(&picture(planes)).unwrap();
            assert_eq!(coded, new.encode(&picture(planes)).unwrap());
        }
    }
}

#[test]
fn a_reference_reads_planes_larger_than_the_frame_as_the_frame_alone() {
    let (w, h) = (40, 24);
    let exact = noise(w, h, 5);
    // The same frame in planes of 64 × 64 and 32 × 32, other samples past its edges.
    let mut padded: [Plane; 3] =
        std::array::from_fn(|plane| Plane::new(64 >> plane.min(1), 64 >> plane.min(1), 999));
    for (plane, (p, samples)) in padded.iter_mut().zip(&exact).enumerate() {
        let pw = w.div_ceil(1 << plane.min(1));
        for (y, line) in samples.chunks(pw).enumerate() {
            p.row_mut(0, y, pw).copy_from_slice(line);
        }
    }
    let a = Reference::new(&exact, w, h).unwrap();
    let b = Reference::of_planes(&padded, w, h).unwrap();
    let source = Plane::new(64, 64, 100);
    for (x, y, n) in [(0, 0, 16), (24, 8, 16), (32, 16, 8), (8, 0, 32)] {
        for (dx, dy) in [(0, 0), (-3, 2), (5, -7), (30, 30), (-40, -40)] {
            for half in [(false, false), (true, false), (false, true), (true, true)] {
                let at = (x, y, n);
                assert_eq!(
                    a.sad(&source, at, (dx, dy), half),
                    b.sad(&source, at, (dx, dy), half)
                );
            }
            let sparse = |r: &Reference<'_>| r.sad_sparse(&source, (x, y, n), (dx, dy));
            assert_eq!(sparse(&a), sparse(&b));
            for plane in 0..3 {
                let (side, sub) = (n >> plane.min(1), plane.min(1));
                let mv = [dy as i32 * 8 + 2, dx as i32 * 8 - 6];
                let (mut one, mut other) = (vec![0; side * side], vec![0; side * side]);
                predict(&a, plane, x >> sub, y >> sub, side, side, mv, 8, &mut one);
                predict(&b, plane, x >> sub, y >> sub, side, side, mv, 8, &mut other);
                assert_eq!(one, other, "plane {plane} at {x}, {y} by {mv:?}");
            }
        }
    }
    // Planes smaller than the frame, or a window of one, are refused.
    assert!(Reference::of_planes(&padded, 65, 24).is_none());
    assert!(Reference::of_planes(&padded, 40, 65).is_none());
    let window: [Plane; 3] = std::array::from_fn(|_| Plane::window(8, 0, 64, 64));
    assert!(Reference::of_planes(&window, 40, 24).is_none());
}

#[test]
fn a_kept_grid_comes_back_empty() {
    let spare = Spare::default();
    let mut grid = spare.grid(32, 16);
    let coded = Entry {
        size: 3,
        y_mode: 9,
        skip: true,
        inter: true,
        mv: [-8, 24],
        written: true,
    };
    grid.fill(0, 0, 32, coded);
    assert_eq!(grid.entry(15, 31), coded);
    spare.keep_grid(grid);
    // The next frame's grid holds nothing of the frame before, whatever reads it first.
    let again = spare.grid(32, 16);
    for r in 0..16 {
        for c in 0..32 {
            assert_eq!(again.entry(r, c), Entry::default(), "at {r}, {c}");
        }
    }
    // A grid of another size is not the kept one, and is empty too.
    let mut again = again;
    again.fill(0, 0, 32, coded);
    spare.keep_grid(again);
    let other = spare.grid(16, 16);
    assert_eq!(other.dims(), (16, 16));
    assert_eq!(other.entry(3, 3), Entry::default());
}

#[test]
fn three_sets_of_planes_are_kept_and_each_is_used_again() {
    assert_eq!(KEPT, 3);
    let spare = Spare::default();
    let sets: Vec<_> = (0..5).map(|_| spare.planes(128, 64)).collect();
    let made: Vec<_> = sets
        .iter()
        .map(|set| set[0].whole().unwrap().as_ptr())
        .collect();
    // A frame's source, the room for its CDEF and the reference before: three are kept,
    // and the rest freed.
    for set in sets {
        spare.keep(set);
    }
    assert_eq!(spare.0.lock().unwrap().planes.len(), 3);
    let kept: Vec<_> = {
        let held = spare.0.lock().unwrap();
        held.planes
            .iter()
            .map(|set| set[0].whole().unwrap().as_ptr())
            .collect()
    };
    assert_eq!(kept, made[..3]);
    // The next three taken are those three, each once; then none is left.
    let mut taken: Vec<_> = (0..3)
        .map(|_| spare.planes(128, 64)[0].whole().unwrap().as_ptr())
        .collect();
    taken.sort();
    let mut kept = kept;
    kept.sort();
    assert_eq!(taken, kept);
    assert!(spare.0.lock().unwrap().planes.is_empty());
}
