use super::*;
use crate::intra::Edges;
use crate::mvpred::Motion;
use crate::plane::Strip;

/// A macroblock's samples by a formula of plane, column and row.
fn samples(of: impl Fn(usize, usize, usize) -> u8) -> Samples {
    let chroma = |p| std::array::from_fn(|y| std::array::from_fn(|x| of(p, x, y)));
    Samples {
        y: std::array::from_fn(|y| std::array::from_fn(|x| of(0, x, y))),
        c: [chroma(1), chroma(2)],
    }
}

/// Nothing around a macroblock but, if `value` is given, flat samples of it on every side.
fn near(value: Option<u8>) -> Near {
    let there = value.is_some();
    let (v, edges) = (
        value.unwrap_or(0),
        Edges {
            left: there,
            top: there,
            top_right: there,
            top_left: there,
        },
    );
    let chroma = Around {
        top: [v; 8],
        left: [v; 8],
        corner: v,
        edges,
    };
    Near {
        luma: Around {
            top: [v; 16],
            left: [v; 16],
            corner: v,
            edges,
        },
        above_right: [v; 8],
        chroma: [chroma; 2],
        motion: mvpred::Around::default(),
        left_modes: [if there { 2 } else { NO_MODE }; 4],
        above_modes: [if there { 2 } else { NO_MODE }; 4],
    }
}

#[test]
fn noise_at_the_finest_quantiser_goes_raw_and_flat_goes_whole() {
    let noise = samples(|p, x, y| ((p * 77 + x * 151 + y * 211) ^ (x * y * 37)) as u8);
    let mut levels = vec![5];
    let coded = Analyst::new(0).code(&noise, &near(None), None, &mut levels);
    assert_eq!((coded.mb.kind, levels.len()), (Kind::IPcm, 385));
    assert_eq!(coded.samples.y, noise.y);
    assert_eq!(
        (levels[1], levels[384]),
        (i16::from(noise.y[0][0]), i16::from(noise.c[1][7][7]))
    );

    let flat = samples(|_, _, _| 90);
    levels.clear();
    let coded = Analyst::new(30).code(&flat, &near(Some(90)), None, &mut levels);
    assert_eq!((coded.mb.kind, coded.mb.cbp), (Kind::I16x16, 0));
    assert!(levels.is_empty() && coded.samples.y == flat.y);
}

#[test]
fn a_predicted_macroblock_is_skipped_moved_or_split_as_its_parts_move() {
    // A reference picture of 6 × 3 macroblocks, and the middle of it moved.
    let reference = |x: isize, y: isize| {
        let (x, y) = (x as f64, y as f64);
        (128.0 + 55.0 * (x / 3.1 + y / 9.0).sin() + 60.0 * (y / 3.7 - x / 8.0).cos()) as u8
    };
    let strips: Vec<Strip> = (0..3isize)
        .map(|row| {
            let mut s = Strip::new(6);
            for (i, v) in s.y.iter_mut().enumerate() {
                *v = reference(i as isize % 96, 16 * row + i as isize / 96 - 4);
            }
            for c in &mut s.c {
                c.fill(100);
            }
            s
        })
        .collect();
    let mut window = Window::default();
    window.fill((-32, 76), 3, |row| strips.get(row));
    let from = From {
        window: &window,
        x: 32,
        y: 16,
        width: 96,
    };
    let coded = |by: &dyn Fn(usize, usize) -> (isize, isize)| {
        let moved = samples(|p, x, y| {
            if p > 0 {
                return 100;
            }
            let (dx, dy) = by(x, y);
            reference(32 + x as isize + dx, 16 + y as isize + dy)
        });
        let mut near = near(Some(0));
        near.motion.left = [Motion::Moves([0, 0]); 2];
        Analyst::new(24).code(&moved, &near, Some(&from), &mut Vec::new())
    };
    assert_eq!(coded(&|_, _| (0, 0)).mb.kind, Kind::PSkip);
    let whole = coded(&|_, _| (3, -2)).mb;
    assert_eq!((whole.kind, whole.mv), (Kind::P16x16, [[12, -8]; 4]));
    let rows = coded(&|_, y| if y < 8 { (3, 0) } else { (-3, 1) }).mb;
    assert_eq!(rows.kind, Kind::P16x8);
    assert_eq!(rows.mv, [[12, 0], [12, 0], [-12, 4], [-12, 4]]);
    let columns = coded(&|x, _| if x < 8 { (3, 0) } else { (-3, 1) }).mb;
    assert_eq!(columns.kind, Kind::P8x16);
    let quarters = coded(&|x, y| if (x < 8) == (y < 8) { (3, 0) } else { (-3, 1) }).mb;
    assert_eq!(quarters.kind, Kind::P8x8);
    // What no vector gives is coded from the samples beside it.
    let flat = samples(|p, _, _| if p > 0 { 100 } else { 0 });
    let coded = Analyst::new(24).code(&flat, &near(Some(0)), Some(&from), &mut Vec::new());
    assert!(coded.mb.kind.intra());
}
