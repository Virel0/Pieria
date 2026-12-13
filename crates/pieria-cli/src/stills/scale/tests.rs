use super::*;

#[test]
fn the_kernel_is_keys_cubic_with_a_of_minus_six_tenths() {
    assert!((cubic(0.0) - 1.0).abs() < 1e-12);
    assert!((cubic(0.25) - 0.871_875).abs() < 1e-9);
    assert!((cubic(0.75) - 0.240_625).abs() < 1e-9);
    assert!(cubic(1.0).abs() < 1e-12 && cubic(2.0).abs() < 1e-12);
    assert!((cubic(1.75) + 0.028_125).abs() < 1e-9);
}

#[test]
fn every_samples_taps_add_up_to_one() {
    for (from, to) in [(64, 16), (1920, 320), (1080, 180), (5, 7), (1, 3), (3, 1)] {
        for t in taps(from, to) {
            assert_eq!(t.weights.iter().sum::<i32>(), 1 << WEIGHT);
            assert!(t.first + t.weights.len() <= from);
        }
    }
}

/// What ffmpeg's `scale` makes of one bright sample, seen as a black box: up two times and
/// down four times (`docs/observations/stills.md`).
#[test]
fn an_impulse_resizes_as_ffmpeg_resizes_it() {
    let mut line = vec![16_u8; 64];
    line[32] = 235;
    let up = resize(&line, (64, 1), (128, 1), Range::Same);
    assert_eq!(
        up[58..72],
        [16, 16, 16, 10, 0, 69, 207, 207, 69, 0, 10, 16, 16, 16]
    );
    let down = resize(&line, (64, 1), (16, 1), Range::Same);
    assert_eq!(down[4..12], [16, 16, 13, 38, 56, 11, 16, 16]);
}

#[test]
fn a_flat_plane_stays_flat_and_widens_as_ffmpeg_does() {
    let flat = vec![43_u8; 50 * 30];
    assert!(
        resize(&flat, (50, 30), (16, 9), Range::Same)
            .iter()
            .all(|&s| s == 43)
    );
    // ffmpeg's `format=gray` makes 31 of limited-range 43, and 33 of 44.
    assert!(
        resize(&flat, (50, 30), (16, 9), Range::LumaToFull)
            .iter()
            .all(|&s| s == 31)
    );
    let flat = vec![44_u8; 50 * 30];
    assert!(
        resize(&flat, (50, 30), (16, 9), Range::LumaToFull)
            .iter()
            .all(|&s| s == 33)
    );
    for y in 0..=255_u8 {
        let want = ((f64::from(y) - 16.0) * 255.0 / 219.0)
            .round()
            .clamp(0.0, 255.0) as u8;
        assert_eq!(
            resize(&[y; 4], (2, 2), (1, 1), Range::LumaToFull),
            [want],
            "{y}"
        );
    }
    assert_eq!(
        resize(&[128; 4], (2, 2), (1, 1), Range::ChromaToFull),
        [128]
    );
    assert_eq!(
        resize(&[240; 4], (2, 2), (1, 1), Range::ChromaToFull),
        [255]
    );
    // Chroma rounds down, as ffmpeg's does: (17 − 128) × 255 / 224 + 128 = 1.64, and 16 makes
    // 0.5.
    assert_eq!(resize(&[17; 4], (2, 2), (1, 1), Range::ChromaToFull), [1]);
    assert_eq!(resize(&[16; 4], (2, 2), (1, 1), Range::ChromaToFull), [0]);
    assert_eq!(
        resize(&[129; 4], (2, 2), (1, 1), Range::ChromaToFull),
        [129]
    );
}

/// `values` resized in floating point as first written: across, then down, each output value
/// summed over its taps in order.
pub(crate) fn values_resized_as_first_written(
    values: &[f64],
    (width, height): (usize, usize),
    (to_width, to_height): (usize, usize),
) -> Vec<f64> {
    let one = f64::from(1_u32 << WEIGHT);
    let apply = |t: &Taps, line: &mut dyn Iterator<Item = f64>| -> f64 {
        t.weights
            .iter()
            .zip(line)
            .map(|(&w, v)| f64::from(w) / one * v)
            .sum()
    };
    let across = taps(width, to_width);
    let mut rows = vec![0.0; to_width * height];
    for (row, line) in rows
        .chunks_mut(to_width.max(1))
        .zip(values.chunks(width.max(1)))
    {
        for (out, t) in row.iter_mut().zip(&across) {
            *out = apply(
                t,
                &mut line.get(t.first..).unwrap_or_default().iter().copied(),
            );
        }
    }
    let mut out = vec![0.0; to_width * to_height];
    for (line, t) in out
        .chunks_mut(to_width.max(1))
        .zip(&taps(height, to_height))
    {
        for (x, o) in line.iter_mut().enumerate() {
            let column = rows.get(t.first * to_width + x..).unwrap_or_default();
            *o = apply(t, &mut column.iter().step_by(to_width.max(1)).copied());
        }
    }
    out
}

#[test]
fn resizes_rows_as_first_written_on_any_thread_count() {
    let mut state = 1_u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 11) as f64 / (1_u64 << 53) as f64 * 300.0 - 20.0
    };
    for (from, to) in [
        ((640, 360), (160, 90)),
        ((333, 187), (160, 90)),
        ((96, 64), (160, 106)),
        ((7, 5), (3, 2)),
        ((1, 1), (2, 2)),
    ] {
        let values: Vec<f64> = (0..from.0 * from.1).map(|_| next()).collect();
        let want = values_resized_as_first_written(&values, from, to);
        let row = |r: usize, out: &mut Vec<f64>| {
            if let Some(line) = values.chunks(from.0).nth(r) {
                out.extend_from_slice(line);
            }
        };
        for threads in [1, 2, 4, 1000] {
            let got = resize_rows(from, to, threads, &row);
            assert!(
                got.iter()
                    .zip(&want)
                    .all(|(a, b)| a.to_bits() == b.to_bits())
                    && got.len() == want.len(),
                "{from:?} to {to:?} on {threads} threads"
            );
        }
    }
}
