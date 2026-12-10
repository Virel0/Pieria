use super::*;
use crate::bits::Bits;
use crate::encoder::analysis::Analysed;
use crate::encoder::mdct::{LONG, SHORT, Transform};
use crate::encoder::psycho::{MAX_BANDS, model};
use crate::ics::{Info, Rate};
use crate::tns::Tns;

/// A long window's lines at 44.1 kHz of a span quiet but for a decaying burst of noise in its
/// second half: lines that predict each other well.
fn burst_lines() -> Vec<f32> {
    let mut x = 9u32;
    let span: Vec<f32> = (0..2048)
        .map(|n| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let noise = (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
            if n >= 1400 {
                noise * (-((n - 1400) as f32) / 150.0).exp()
            } else {
                0.001 * noise
            }
        })
        .collect();
    let mut lines = vec![0.0f32; 1024];
    Transform::default().long(&span, LONG, &mut lines);
    lines
}

fn long_info(max_sfb: usize) -> Info {
    Info {
        sequence: LONG,
        shape: 1,
        max_sfb,
        groups: [1, 0, 0, 0, 0, 0, 0, 0],
        group_count: 1,
    }
}

#[test]
fn a_burst_gets_a_filter_that_the_decoder_undoes() {
    let m = model(4);
    let ranges = &m.long.ranges;
    let (first, end, length) = reach(ranges, m.rate, 1024, m.tns_reach.0, ranges.len()).unwrap();
    // From about 1.4 kHz to the rate's reach, band 42 at 44.1 kHz; counted from band 49.
    assert_eq!(
        (first, end, usize::from(length)),
        (14, 42, ranges.len() - 14)
    );
    let original = burst_lines();
    let mut lines = original.clone();
    let (lo, hi) = (ranges[first].0, ranges[end - 1].1);
    let filter = shape(&mut lines[lo..hi], (first as u8, length), false).unwrap();
    let before: f32 = original[lo..hi].iter().map(|v| v * v).sum();
    let after: f32 = lines[lo..hi].iter().map(|v| v * v).sum();
    assert!(after < 0.35 * before, "{after} {before}");
    // Written, read back by the decoder's reader and run by its filter: the lines come back.
    let shaping = Shaping {
        filters: [Some(filter), None, None, None, None, None, None, None],
    };
    let mut w = Writer::default();
    shaping.write(&mut w, false);
    assert_eq!(w.len() as u32, 1 + shaping.bits(false));
    let bytes = w.finish();
    let mut tns = Tns::default();
    tns.read(&mut Bits::new(&bytes), false).unwrap();
    tns.apply(&mut lines, &long_info(49), &Rate::new(4).unwrap());
    let peak = original.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    for (a, b) in lines.iter().zip(&original) {
        assert!((a - b).abs() < 1e-4 * peak, "{a} {b}");
    }
}

#[test]
fn steady_noise_gets_no_filter() {
    let mut x = 3u32;
    let mut lines: Vec<f32> = (0..1024)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5
        })
        .collect();
    assert_eq!(shape(&mut lines[100..700], (19, 30), false), None);
    assert_eq!(shape(&mut [0.0; 64], (10, 4), true), None);
}

#[test]
fn compressed_indexes_and_short_windows_round_trip() {
    let filter = Filter {
        length: 9,
        first: 5,
        order: 3,
        indexes: [3, -4, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    };
    let wide = Filter {
        indexes: [7, -8, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ..filter
    };
    assert!(filter.compressed() && !wide.compressed());
    let shaping = Shaping {
        filters: [None, Some(filter), None, Some(wide), None, None, None, None],
    };
    let mut w = Writer::default();
    shaping.write(&mut w, true);
    assert_eq!(w.len() as u32, 1 + shaping.bits(true));
    let bytes = w.finish();
    let mut tns = Tns::default();
    tns.read(&mut Bits::new(&bytes), true).unwrap();
    // An impulse at the bottom of window 1's filtered lines spreads as the filter's coefficients
    // say, in both windows the same way as the encoder's own synthesis would undo.
    let info = Info {
        sequence: SHORT,
        max_sfb: 14,
        groups: [8, 0, 0, 0, 0, 0, 0, 0],
        ..long_info(14)
    };
    let rate = Rate::new(4).unwrap();
    let edges = info.bands(&rate);
    let start = usize::from(edges[14 - 9]);
    for (w, f) in [(1usize, filter), (3, wide)] {
        let mut lines = vec![0.0f32; 1024];
        let mut original = vec![0.0f32; 1024];
        // The decoder runs a filter to the window's last band, 128 lines.
        let part = 128 * w + start..128 * w + 128;
        for (i, v) in original[part.clone()].iter_mut().enumerate() {
            *v = ((i * 7 % 11) as f32 - 5.0) / 5.0;
        }
        run(&f, &original[part.clone()], &mut lines[part]);
        tns.apply(&mut lines, &info, &rate);
        for (a, b) in lines.iter().zip(&original) {
            assert!((a - b).abs() < 1e-4, "{w} {a} {b}");
        }
    }
}

#[test]
fn the_analysis_shapes_a_burst_and_keeps_each_bands_ratio() {
    let m = model(4);
    let mut span = vec![0.0f32; 2048];
    let mut x = 5u32;
    for (n, s) in span.iter_mut().enumerate().skip(1500) {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *s = ((x >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * (-((n - 1500) as f32) / 100.0).exp();
    }
    let top = (m.long.ranges.len(), m.short.ranges.len());
    let a = Analysed::new(m, &mut Transform::default(), &span, long_info(0), top, 1024);
    assert!(a.tns.filters[0].is_some());
    // The same span unfiltered: each band's energy and allowed noise as the model gives them.
    let mut plain = vec![0.0f32; 1024];
    Transform::default().long(&span, LONG, &mut plain);
    let (mut energy, mut allowed) = ([0.0f32; MAX_BANDS], [0.0f32; MAX_BANDS]);
    m.long.thresholds(&plain, &mut energy, &mut allowed);
    let mut changed = 0;
    for b in &a.bands {
        let k = usize::from(b.band);
        // Each band's energy is what the filter left in its lines...
        let e: f32 = a.xr[b.start..b.end].iter().map(|v| v * v).sum();
        assert!(
            (e - b.energy).abs() <= 1e-3 * e.max(1e-12),
            "{e} {}",
            b.energy
        );
        // ...and its allowed noise moved with it, keeping the unfiltered band's ratio.
        let (before, after) = (energy[k] / allowed[k], b.energy / b.allowed);
        assert!(
            (after - before).abs() <= 1e-3 * before.max(1e-12),
            "band {k}: {after} {before}"
        );
        if (b.energy - energy[k]).abs() > 0.1 * energy[k] {
            changed += 1;
        }
    }
    assert!(changed > 5, "{changed}");
    // Steady noise: no filter.
    let steady: Vec<f32> = (0..2048)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5
        })
        .collect();
    let t = Analysed::new(
        m,
        &mut Transform::default(),
        &steady,
        long_info(0),
        top,
        1024,
    );
    assert!(!t.tns.any());
}
