use crate::twins::{self, Prediction};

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
