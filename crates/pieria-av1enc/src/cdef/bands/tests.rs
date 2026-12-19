use super::apply_on;
use crate::cdef::choose::{by_quantizer, luma_by_quantizer};
use crate::cdef::{Cdef, Choices, apply};
use crate::deblock::Area;
use crate::ec::tests::Lcg;
use crate::frame::{Block, FrameState, Grid};
use crate::plane::Plane;

/// A frame area of `w` × `h` luma samples at `bit_depth`.
fn area(w: usize, h: usize, bit_depth: u8) -> Area {
    Area {
        width: w,
        height: h,
        mi_cols: 2 * w.div_ceil(8),
        mi_rows: 2 * h.div_ceil(8),
        bit_depth,
    }
}

/// Three planes of a 4:2:0 frame of `w` × `h` luma samples: a pattern under noise, `scale`
/// times as large.
fn planes(w: usize, h: usize, scale: usize, rng: &mut Lcg) -> [Plane; 3] {
    std::array::from_fn(|plane| {
        let sub = usize::from(plane > 0);
        let mut p = Plane::new(w >> sub, h >> sub, 0);
        for y in 0..h >> sub {
            for x in 0..w >> sub {
                let v = (x * 5 + y * 11) % 90 + (rng.next() % 40) as usize + 30 * plane;
                p.set(x, y, (v * scale + (rng.next() as usize % scale)) as u16);
            }
        }
        p
    })
}

/// A grid of 8 × 8 blocks, each skipped or not as `skip` says.
fn grid(a: Area, mut skip: impl FnMut(usize, usize) -> bool) -> Grid {
    let mut g = Grid::new(a.mi_cols, a.mi_rows);
    for r in (0..a.mi_rows).step_by(2) {
        for c in (0..a.mi_cols).step_by(2) {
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

fn all(planes: &[Plane; 3], w: usize, h: usize) -> Vec<i32> {
    let mut out = Vec::new();
    for (plane, p) in planes.iter().enumerate() {
        let sub = usize::from(plane > 0);
        for y in 0..h >> sub {
            out.extend((0..w >> sub).map(|x| p.at(x, y)));
        }
    }
    out
}

#[test]
fn threads_filter_as_one_does() {
    // Three superblock rows and a part of a fourth, two sets, some blocks skipped and some
    // 64 × 64 blocks without a set: every thread count gives the one-thread frame, with
    // both planes' strengths, luma's alone, chroma's alone and none.
    for bit_depth in [8, 10] {
        threads_filter_alike_at(bit_depth);
    }
}

fn threads_filter_alike_at(bit_depth: u8) {
    let mut rng = Lcg(7);
    let (w, h) = (192, 208);
    let a = area(w, h, bit_depth);
    let input = planes(w, h, 1 << (bit_depth - 8), &mut rng);
    let g = grid(a, |r, c| (r / 2 + c / 2) % 5 == 0);
    let choices = Choices {
        cols: 3,
        idx: vec![0, 1, -1, 1, 0, 1, 0, -1, 1, 1, 0, 0],
    };
    for (y, uv) in [
        ([(9, 2), (4, 1)], [(6, 2), (0, 4)]),
        ([(9, 2), (0, 2)], [(0, 0), (0, 0)]),
        ([(0, 0), (0, 0)], [(3, 0), (15, 4)]),
        ([(0, 0), (0, 0)], [(0, 0), (0, 0)]),
    ] {
        let mut cdef = Cdef {
            damping: 4,
            bits: 1,
            ..Cdef::default()
        };
        cdef.y[..2].copy_from_slice(&y);
        cdef.uv[..2].copy_from_slice(&uv);
        let one = apply(&input, &g, a, &cdef, &choices);
        if y != [(0, 0), (0, 0)] || uv != [(0, 0), (0, 0)] {
            assert_ne!(all(&one, w, h), all(&input, w, h));
        }
        for threads in [1, 2, 3, 16] {
            let many = apply_on(&input, &g, a, (&cdef, &choices), threads).unwrap();
            assert_eq!(all(&many, w, h), all(&one, w, h), "{threads} threads");
        }
    }
}

#[test]
fn strengths_follow_the_quantizer_without_a_search() {
    assert_eq!(luma_by_quantizer(1), (0, 2));
    assert_eq!(luma_by_quantizer(7), (0, 2));
    assert_eq!(luma_by_quantizer(8), (1, 2));
    assert_eq!(luma_by_quantizer(120), (8, 2));
    assert_eq!(luma_by_quantizer(231), (14, 2));
    assert_eq!(luma_by_quantizer(232), (15, 2));
    assert_eq!(luma_by_quantizer(255), (15, 2));
    // One set for the frame: luma by the quantizer, chroma left alone, the damping the
    // search's; a 64 × 64 block codes its set unless every block in it is skipped.
    let (w, h) = (128, 64);
    let a = area(w, h, 8);
    let mut rng = Lcg(8);
    let source = planes(w, h, 1, &mut rng);
    let frame = FrameState {
        bit_depth: 8,
        qindex: 150,
        width: w,
        height: h,
        mi_cols: a.mi_cols,
        mi_rows: a.mi_rows,
        recon: source.clone(),
        source,
        grid: grid(a, |_, c| c < 16),
    };
    let (cdef, choices) = by_quantizer(&frame);
    assert_eq!((cdef.bits, cdef.damping), (0, 5));
    assert_eq!((cdef.y[0], cdef.uv[0]), ((9, 2), (0, 0)));
    assert_eq!((choices.cols, choices.idx), (2, vec![-1, 0]));
}
