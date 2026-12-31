use crate::twins::{self, Halves, Planes, Prediction, Quarter};

/// A small linear congruential generator, so the tests need no crate.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    /// A number from `low` to `high`, both included.
    fn range(&mut self, low: i64, high: i64) -> i64 {
        low + (self.next() % (high - low + 1) as u64) as i64
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

/// Checks every way of adding `coefficients`' inverse DCT to `prediction` gives the same.
fn check_block(coefficients: &[(usize, i32)], prediction: &[u8; 64], intra: bool) {
    let a = twins::idct_add(coefficients, prediction, intra);
    if let Some(wide) = a.wide {
        assert_eq!(wide, a.twin, "{coefficients:?}");
    }
    assert_eq!(a.decoder, a.reference, "{coefficients:?}");
    if let Some(twin) = a.twin {
        assert_eq!(twin, a.reference, "{coefficients:?}");
    }
}

#[test]
fn idct_add_matches_its_twin_and_the_transform_it_replaces() {
    let mut rng = Lcg(5);
    for i in 0..30_000 {
        // From one coefficient to all 64, low frequencies more often, values across the range
        // and small ones, with the (7, 7) mismatch control often sets.
        let count = 1 + rng.next() as usize % [2, 4, 9, 20, 64][i % 5];
        let shift = i % 11;
        let mut coefficients: Vec<(usize, i32)> = (0..count)
            .map(|_| {
                let at = (rng.next() % [8, 24, 64][i % 3]) as usize;
                (at, rng.range(-2048, 2047) as i32 >> shift)
            })
            .collect();
        if i % 2 == 0 {
            coefficients.push((63, if i % 4 == 0 { 1 } else { -1 }));
        }
        let prediction: [u8; 64] = rng.bytes(64).try_into().unwrap();
        check_block(&coefficients, &prediction, i % 7 == 0);
    }
}

#[test]
fn idct_add_takes_dc_corners_halves_and_near_halves_alike() {
    let mut rng = Lcg(9);
    let prediction: [u8; 64] = rng.bytes(64).try_into().unwrap();
    for f in -2048..2048 {
        for corner in [0, 1, -1, 5] {
            check_block(&[(0, f), (63, corner)], &prediction, f % 3 == 0);
        }
    }
    // Exact halves: a lone (4, 4), and (0, 4) beside the DC term.
    for f in [-484, -4, 4, 12, 484, 2044] {
        check_block(&[(36, f)], &prediction, false);
        check_block(&[(0, 8), (4, f)], &prediction, false);
    }
    // A sample 0.49999999999972 from the top row's coefficients.
    let row = [-61, 101, -128, -10, 0, -4, 182, 31];
    let coefficients: Vec<_> = row.iter().copied().enumerate().collect();
    check_block(&coefficients, &prediction, true);
    // Sums far outside [-256, 255] saturate.
    check_block(&[(0, 2047), (1, 2047), (8, 2047)], &prediction, false);
    check_block(&[(0, -2048), (1, -2048), (8, -2048)], &prediction, false);
}

/// A random prediction of a block `size` samples wide from a plane at most 40 samples each
/// way, reading inside it or, now and then, past its edges or its data.
fn random_prediction<'a>(rng: &mut Lcg, plane: &'a [u8], size: usize) -> Prediction<'a> {
    let width = rng.range(size as i64, 40) as usize;
    let height = rng.range(2, 40) as usize;
    let lines = [1, 2, 4, 8, 16][rng.next() as usize % 5].min(height);
    let field = (rng.next().is_multiple_of(3)).then(|| rng.next() as usize % 2);
    let rows = if field.is_some() { height / 2 } else { height };
    let flags = (
        rng.next().is_multiple_of(2),
        rng.next().is_multiple_of(2),
        rng.next().is_multiple_of(2),
    );
    // Usually inside the plane, as the decoder asks; sometimes past it.
    let stray = rng.next().is_multiple_of(8);
    let x = rng.range(0, (width - size) as i64 + if stray { 4 } else { 0 }) as usize;
    let y = rng.range(
        0,
        rows.saturating_sub(lines) as i64 + if stray { 4 } else { 0 },
    ) as usize;
    let stride = rng.range(size as i64, 48) as usize;
    let out_lines = lines + rng.range(-1, 2).max(0) as usize;
    let offset = rng.range(0, 8) as usize;
    let out = rng.bytes(offset + stride * out_lines);
    Prediction {
        plane: plane
            .get(..(width * height).min(plane.len()))
            .unwrap_or_default(),
        width,
        height,
        field,
        x,
        y,
        size,
        lines,
        flags,
        out,
        offset,
        stride,
    }
}

#[test]
fn predictions_match_their_twin() {
    let mut rng = Lcg(3);
    let plane = rng.bytes(40 * 40);
    for i in 0..40_000 {
        let size = if i % 2 == 0 { 16 } else { 8 };
        let p = random_prediction(&mut rng, &plane, size);
        let (wide, twin) = twins::predict(&p);
        assert_eq!(wide, twin, "{i}");
    }
}

#[test]
fn paired_predictions_match_their_twin() {
    let mut rng = Lcg(4);
    let cb_plane = rng.bytes(40 * 40);
    let cr_plane = rng.bytes(40 * 40);
    for i in 0..40_000 {
        let cb = random_prediction(&mut rng, &cb_plane, 8);
        // Mostly the same place and shape in the other plane, as the decoder pairs them.
        let cr = if i % 5 == 0 {
            random_prediction(&mut rng, &cr_plane, 8)
        } else {
            Prediction {
                plane: cr_plane.get(..cb.plane.len()).unwrap_or_default(),
                out: rng.bytes(cb.out.len()),
                ..cb.clone()
            }
        };
        let [wide_cb, wide_cr, twin_cb, twin_cr] = twins::predict_pair(&cb, &cr);
        assert_eq!((wide_cb, wide_cr), (twin_cb, twin_cr), "{i}");
    }
}

#[test]
fn predictions_rounded_down_match_their_twin() {
    let mut rng = Lcg(5);
    let plane = rng.bytes(40 * 40);
    let mut differ = 0;
    for i in 0..40_000 {
        let size = if i % 2 == 0 { 16 } else { 8 };
        let p = random_prediction(&mut rng, &plane, size);
        let (wide, twin) = twins::predict_down(&p);
        assert_eq!(wide, twin, "{i}");
        differ += usize::from(twin != twins::predict(&p).1);
        if size == 8 {
            let other = Prediction {
                out: rng.bytes(p.out.len()),
                ..p.clone()
            };
            let [wide_cb, wide_cr, twin_cb, twin_cr] = twins::predict_pair_down(&p, &other);
            assert_eq!((wide_cb, wide_cr), (twin_cb, twin_cr), "{i}");
        }
    }
    assert!(differ > 10_000, "{differ}");
}

/// Both means of a line of ones and twos, and their lines below, by hand.
#[test]
fn means_round_up_or_down() {
    let plane: Vec<u8> = [1, 2].repeat(8 * 9 + 8);
    let p = |flags| Prediction {
        plane: &plane,
        width: 17,
        height: 9,
        field: None,
        x: 0,
        y: 0,
        size: 8,
        lines: 8,
        flags,
        out: vec![0; 64],
        offset: 0,
        stride: 8,
    };
    // Lines of 17 alternate: across and down, a 1 and a 2; on the diagonal, two of each.
    for flags in [(true, false, false), (false, true, false)] {
        assert_eq!(twins::predict(&p(flags)).0, [2; 64]);
        assert_eq!(twins::predict_down(&p(flags)).0, [1; 64]);
    }
    let both = (true, true, false);
    assert_eq!(twins::predict(&p(both)).0, [2; 64]);
    assert_eq!(twins::predict_down(&p(both)).0, [1; 64]);
}

#[test]
fn quarter_sample_predictions_match_their_twin() {
    let mut rng = Lcg(6);
    let mut plane = rng.bytes(40 * 40);
    // Runs of black and white take the filter past both ends of a sample's range.
    for run in plane.chunks_mut(5).step_by(3) {
        run.fill(if run.len() > 2 && run[0] > 127 {
            255
        } else {
            0
        });
    }
    for i in 0..40_000_u32 {
        let size = if i % 2 == 0 { 16 } else { 8 };
        let p = random_prediction(&mut rng, &plane, size);
        let by = Quarter {
            right: (i >> 1 & 3) as u8,
            down: (i >> 3 & 3) as u8,
            floor: i >> 5 & 1 == 1,
            average: i >> 6 & 1 == 1,
        };
        let (wide, twin) = twins::quarter(&p, by);
        assert_eq!(wide, twin, "{i} {by:?} {} lines", p.lines);
    }
}

/// Checks lines of `W` samples, on a cache line's place or not, short of the last one or not.
fn check_stream<const W: usize>(rng: &mut Lcg) {
    for i in 0..if cfg!(miri) { 100 } else { 2_000 } {
        let stride = W + [0, 64, 1, 16][i % 4];
        let lines = rng.range(1, 16) as usize;
        let from: Vec<[u8; W]> = (0..lines)
            .map(|_| rng.bytes(W).try_into().unwrap())
            .collect();
        let short = i / 4 % 2;
        let out = rng.bytes(stride * (lines - 1) + W - short);
        let [wide, twin] = twins::stream(&from, &out, stride, [0, 16, 3][i % 3]);
        assert_eq!(wide, twin, "{i}");
        let after = twin.chunks(stride).zip(out.chunks(stride));
        for (j, (from, (to, before))) in from.iter().zip(after).enumerate() {
            let written = if j + short < lines { from } else { before };
            assert!(to.starts_with(written), "{i} {j}");
            assert_eq!(to.get(W..), before.get(W..), "{i} {j}");
        }
    }
}

#[test]
fn samples_written_past_the_caches_match_their_twin() {
    let mut rng = Lcg(7);
    check_stream::<64>(&mut rng);
    check_stream::<128>(&mut rng);
}

#[test]
fn whole_macroblocks_match_their_twin() {
    let mut rng = Lcg(8);
    let planes = [40 * 40, 20 * 20, 20 * 20].map(|n| rng.bytes(n));
    let mut formed = 0_u32;
    let count = if cfg!(miri) { 40 } else { 20_000 };
    for i in 0..count {
        let src = Planes {
            planes: planes.each_ref().map(Vec::as_slice),
            // Now and then past the planes' ends.
            at: [40 * 24, 20 * 12].map(|most| rng.range(0, most) as usize),
            stride: [40, 20],
        };
        let by = Halves {
            luma: (i % 5 != 0).then_some((i & 1 != 0, i & 2 != 0)),
            chroma: (i & 4 != 0, i & 8 != 0),
            down: i & 16 != 0,
            average: i & 32 != 0,
        };
        let stride = [16 + i as usize % 3, 8 + i as usize % 2];
        let short = usize::from(i % 50 == 0);
        let out = [stride[0] * 16, stride[1] * 8, stride[1] * 8 - short].map(|n| rng.bytes(n));
        let [wide, twin] = twins::macroblock(&src, by, &out, stride);
        assert_eq!(wide, twin, "{i}");
        assert!(twin.0 || twin.1 == out);
        formed += u32::from(twin.0);
    }
    assert!((count / 2..count * 49 / 50).contains(&formed), "{formed}");
}
