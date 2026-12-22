use super::{Reference, predict, start};

/// The planes of a frame of `w` × `h` luma samples whose sample at `x`, `y` is `f( x, y )`,
/// with chroma planes of 100.
fn planes(w: usize, h: usize, f: impl Fn(usize, usize) -> u16) -> [Vec<u16>; 3] {
    let luma = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| f(x, y))
        .collect();
    let chroma = vec![100; w.div_ceil(2) * h.div_ceil(2)];
    [luma, chroma.clone(), chroma]
}

#[test]
fn planes_of_the_wrong_size_are_refused() {
    let p = vec![0u16; 16];
    assert!(Reference::new(&[p.clone(), vec![0; 4], vec![0; 4]], 4, 4).is_some());
    assert!(Reference::new(&[p.clone(), vec![0; 3], vec![0; 4]], 4, 4).is_none());
    assert!(Reference::new(&[p, vec![0; 4], vec![0; 4]], 4, 3).is_none());
}

#[test]
fn whole_sample_vectors_copy_and_clamp_at_the_edges() {
    let p = planes(16, 16, |x, y| (x + 16 * y) as u16);
    let r = Reference::new(&p, 16, 16).unwrap();
    let mut out = vec![0; 16];
    // Two samples right and one up, from 0, 0: the top row repeats above the frame.
    predict(&r, 0, 0, 0, 4, 4, [-8, 16], 8, &mut out);
    assert_eq!(&out[..4], &[2, 3, 4, 5]);
    assert_eq!(&out[4..8], &[2, 3, 4, 5]);
    assert_eq!(&out[8..12], &[18, 19, 20, 21]);
    // Far past the right edge: the last column throughout.
    predict(&r, 0, 12, 0, 4, 4, [0, 800], 8, &mut out);
    assert!(out.chunks(4).all(|row| row.iter().all(|&s| s == row[0])));
    assert_eq!(out[0], 15);
}

#[test]
fn a_half_sample_on_a_ramp_lands_halfway() {
    // The regular filter at phase 8 is symmetric and sums to 128: on a ramp it gives the
    // midpoint exactly, with the rounding of 7.11.3.2 losing nothing.
    let p = planes(32, 32, |x, _| (4 * x) as u16);
    let r = Reference::new(&p, 32, 32).unwrap();
    let mut out = vec![0; 64];
    predict(&r, 0, 8, 8, 8, 8, [0, 4], 8, &mut out);
    for row in out.chunks(8) {
        assert_eq!(row, &[34, 38, 42, 46, 50, 54, 58, 62]);
    }
    // The four-tap form for blocks 4 wide gives the same on a ramp.
    let mut out = vec![0; 16];
    predict(&r, 0, 8, 8, 4, 4, [0, 4], 8, &mut out);
    assert_eq!(&out[..4], &[34, 38, 42, 46]);
}

#[test]
fn chroma_moves_half_as_far_in_finer_steps() {
    // startX is in 1/1024 samples, plus 32 (`off`): a luma sample's vector (8) moves chroma
    // half a sample (phase 8 of 16).
    assert_eq!(start(0, 0, 0), 32);
    assert_eq!(start(0, 8, 0), 1024 + 32);
    assert_eq!(start(0, 8, 1), 512 + 32);
    assert_eq!(start(3, -2, 1), 3 * 1024 - 128 + 32);
}

#[test]
fn the_planes_are_borrowed_not_copied() {
    let planes = [vec![1u16; 16], vec![2; 4], vec![3; 4]];
    let r = Reference::new(&planes, 4, 4).unwrap();
    for (borrowed, given) in r.planes.iter().zip(&planes) {
        assert!(std::ptr::eq(borrowed.as_ptr(), given.as_ptr()));
    }
}

#[test]
fn the_sum_of_absolute_differences_reads_what_a_window_would() {
    use crate::plane::Plane;
    let hash = |x: usize, y: usize, k: usize| {
        (((x * 37 + y * 101 + k * 13) * 2654435761) >> 7) as u16 % 256
    };
    let p = planes(32, 24, |x, y| hash(x, y, 0));
    let r = Reference::new(&p, 32, 24).unwrap();
    let mut source = Plane::new(32, 24, 0);
    for y in 0..24 {
        for (x, s) in source.row_mut(0, y, 32).iter_mut().enumerate() {
            *s = hash(x, y, 1);
        }
    }
    // Inside the plane, across each edge and wholly outside; whole and half samples.
    for (dx, dy) in [
        (0, 0),
        (3, -2),
        (-9, 1),
        (20, 14),
        (-40, -40),
        (40, 40),
        (15, 7),
    ] {
        for half in [(false, false), (true, false), (false, true)] {
            let (ex, ey) = (i64::from(half.0), i64::from(half.1));
            let mut want = 0u64;
            for i in 0..8 {
                for j in 0..8 {
                    let (cx, cy) = (8 + j + dx, 8 + i + dy);
                    let mean = (r.at(0, cx, cy) + r.at(0, cx + ex, cy + ey) + 1) / 2;
                    want += u64::from(source.at(8 + j as usize, 8 + i as usize).abs_diff(mean));
                }
            }
            let got = r.sad(&source, (8, 8, 8), (dx, dy), half);
            assert_eq!(got, want, "{dx}, {dy}, {half:?}");
        }
    }
}

#[test]
fn whole_sample_components_predict_as_both_filters_would() {
    use super::{ROUND0, ROUND1, SCALE_SUBPEL_BITS, taps};
    use crate::simd;
    let p = planes(40, 36, |x, y| {
        (((x * 37 + y * 101) * 2654435761) >> 7) as u16 % 1024
    });
    let r = Reference::new(&p, 40, 36).unwrap();
    // Vectors whole in one component, in both or in neither, inside the frame and past it.
    let vectors = [
        [0, 6],
        [4, 0],
        [-2, 16],
        [8, -10],
        [0, 0],
        [6, 6],
        [-40, 4],
        [2, 400],
    ];
    for plane in [0, 1] {
        for (w, h) in [(8, 8), (4, 4), (16, 8)] {
            for mv in vectors {
                let mut got = vec![0; w * h];
                predict(&r, plane, 8, 8, w, h, mv, 10, &mut got);
                // 7.11.3.4 in full: both passes with their eight taps.
                let sub = u32::from(plane > 0);
                let (sx, sy) = (start(8, mv[1], sub), start(8, mv[0], sub));
                let (fx, fy) = (((sx >> 6) & 15) as usize, ((sy >> 6) & 15) as usize);
                let (ix, iy) = (sx >> SCALE_SUBPEL_BITS, sy >> SCALE_SUBPEL_BITS);
                let mut window = vec![0; (w + 7) * (h + 7)];
                r.window(plane, ix - 3, iy - 3, w + 7, h + 7, &mut window);
                let hf = taps(if w <= 4 { 4 } else { 0 }, fx);
                let vf = taps(if h <= 4 { 4 } else { 0 }, fy);
                let mut mid = vec![0; w * (h + 7)];
                simd::filter_rows_twin(&window, (w, h + 7), &hf, ROUND0, &mut mid);
                let mut want = vec![0; w * h];
                simd::filter_columns_twin(&mid, (w, h), &vf, (ROUND1, 1023), &mut want);
                assert_eq!(got, want, "plane {plane}, {w} x {h}, {mv:?}");
            }
        }
    }
}

#[test]
fn whole_sample_components_predict_chroma_that_varies_as_both_filters_would() {
    use super::{ROUND0, ROUND1, SCALE_SUBPEL_BITS, taps};
    use crate::simd;
    // Every plane varies from sample to sample, so a chroma block predicted through the
    // wrong pass differs from the two passes in full.
    let hash = |x: usize, y: usize, k: usize| (((x * 37 + y * 101 + k) * 2654435761) >> 7) as u16;
    let plane = |w: usize, h: usize, k: usize| -> Vec<u16> {
        let places = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
        places.map(|(x, y)| hash(x, y, k) % 1024).collect()
    };
    let p = [plane(40, 36, 0), plane(20, 18, 7), plane(20, 18, 13)];
    let r = Reference::new(&p, 40, 36).unwrap();
    // In chroma a luma vector's eighths are sixteenths: phases 0, 2 and 4 among them.
    let vectors = [[0, 4], [4, 0], [0, 2], [2, 0], [16, 6], [-6, 32], [0, 0]];
    for plane in [1, 2] {
        for (w, h) in [(8, 8), (4, 4), (16, 8)] {
            for mv in vectors {
                let mut got = vec![0; w * h];
                predict(&r, plane, 4, 4, w, h, mv, 10, &mut got);
                let (sx, sy) = (start(4, mv[1], 1), start(4, mv[0], 1));
                let (fx, fy) = (((sx >> 6) & 15) as usize, ((sy >> 6) & 15) as usize);
                let (ix, iy) = (sx >> SCALE_SUBPEL_BITS, sy >> SCALE_SUBPEL_BITS);
                let mut window = vec![0; (w + 7) * (h + 7)];
                r.window(plane, ix - 3, iy - 3, w + 7, h + 7, &mut window);
                let hf = taps(if w <= 4 { 4 } else { 0 }, fx);
                let vf = taps(if h <= 4 { 4 } else { 0 }, fy);
                let mut mid = vec![0; w * (h + 7)];
                simd::filter_rows_twin(&window, (w, h + 7), &hf, ROUND0, &mut mid);
                let mut want = vec![0; w * h];
                simd::filter_columns_twin(&mid, (w, h), &vf, (ROUND1, 1023), &mut want);
                assert_eq!(got, want, "plane {plane}, {w} x {h}, {mv:?}");
            }
        }
    }
}

#[test]
fn the_sparse_sum_is_that_of_one_sample_in_sixteen() {
    use crate::plane::Plane;
    let p = planes(40, 36, |x, y| {
        (((x * 37 + y * 101) * 2654435761) >> 7) as u16 % 256
    });
    let r = Reference::new(&p, 40, 36).unwrap();
    let mut source = Plane::new(40, 36, 0);
    for y in 0..36 {
        for x in 0..40 {
            source.set(x, y, ((x * 13 + y * 7) % 256) as u16);
        }
    }
    // Inside the frame, and past its left, top, right and bottom edges, where samples repeat.
    for (dx, dy) in [(0i64, 0i64), (5, -3), (-20, 2), (3, -30), (30, 30)] {
        let mut want = 0u64;
        for i in (2..16).step_by(4) {
            for j in (2..16).step_by(4) {
                let x = (8 + j as i64 + dx).clamp(0, 39) as usize;
                let y = (8 + i as i64 + dy).clamp(0, 35) as usize;
                let s = source.at(8 + j, 8 + i) as u16;
                want += u64::from(s.abs_diff(p[0][y * 40 + x]));
            }
        }
        assert_eq!(
            r.sad_sparse(&source, (8, 8, 16), (dx, dy)),
            want,
            "{dx}, {dy}"
        );
    }
}

#[test]
fn a_reference_past_the_bit_depth_is_filtered_to_samples_within_it() {
    // What a caller may hand in against the documentation: no meaning, but no panic either.
    let p = planes(32, 32, |x, y| {
        if (x + y) % 3 == 0 {
            0
        } else {
            u16::MAX - x as u16
        }
    });
    let r = Reference::new(&p, 32, 32).unwrap();
    for mv in [[0, 6], [2, 0], [-14, 10]] {
        let mut out = vec![-1; 64];
        predict(&r, 0, 8, 8, 8, 8, mv, 10, &mut out);
        assert!(out.iter().all(|s| (0..1024).contains(s)), "{mv:?}");
    }
}
