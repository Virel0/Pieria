use super::*;
use crate::encoder::mdct::{LONG, Transform};
use crate::encoder::psycho::model;
use crate::ics::Info;

/// Noise and a tone over a frame's span, at `level`.
fn span(level: f32) -> Vec<f32> {
    let mut x = 99u32;
    (0..2048)
        .map(|n| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let noise = (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
            level * (0.4 * (n as f32 * 0.07).sin() + 0.1 * noise)
        })
        .collect()
}

fn quantizer(level: f32) -> Quantizer {
    let info = Info {
        sequence: LONG,
        groups: [1, 0, 0, 0, 0, 0, 0, 0],
        group_count: 1,
        ..Info::default()
    };
    let m = model(3);
    let top = (m.long.ranges.len(), m.short.ranges.len());
    Quantizer::new(Analysed::new(
        m,
        &mut Transform::default(),
        &span(level),
        info,
        top,
        1024,
    ))
}

#[test]
fn at_offset_0_every_band_keeps_its_noise_allowed() {
    let q = quantizer(1.0);
    let mut out = Quantized {
        values: [0; 1024],
        exponents: Vec::new(),
        most: Vec::new(),
    };
    q.at(0, &mut out);
    let pow = powers();
    for (b, e) in q.analysed.bands.iter().zip(&out.exponents) {
        // The noise the decoder's dequantizer leaves, against what the band may take.
        let step = e.map_or(0.0, |e| (0.25 * e as f32).exp2());
        let noise: f32 = (b.start..b.end)
            .map(|l| {
                let v = out.values[l];
                let r = pow[v.unsigned_abs() as usize] * step * v.signum() as f32;
                (q.analysed.xr[l] - r).powi(2)
            })
            .sum();
        assert!(
            noise <= b.allowed * 1.0001 || noise <= b.energy,
            "{noise} {}",
            b.allowed
        );
    }
}

#[test]
fn exponents_step_by_at_most_60_and_stay_in_range() {
    for level in [1.0, 1e-4] {
        let q = quantizer(level);
        let mut out = Quantized {
            values: [0; 1024],
            exponents: Vec::new(),
            most: Vec::new(),
        };
        for offset in [LOWEST, -40, 0, 40, HIGHEST] {
            q.at(offset, &mut out);
            let coded: Vec<i32> = out.exponents.iter().flatten().copied().collect();
            assert!(coded.windows(2).all(|w| (w[1] - w[0]).abs() <= STEP));
            assert!(coded.iter().all(|e| (FINEST..=COARSEST).contains(e)));
            assert!(out.values.iter().all(|v| v.abs() <= MOST));
        }
    }
    // Bands far apart: one silent but for a trace, one loud.
    let mut e = vec![Some(-150), None, Some(40), Some(-100)];
    settle(&mut e);
    let coded: Vec<i32> = e.iter().flatten().copied().collect();
    assert!(
        coded.windows(2).all(|w| (w[1] - w[0]).abs() <= STEP),
        "{coded:?}"
    );
}

#[test]
fn higher_offsets_leave_more_noise() {
    let q = quantizer(1.0);
    let mut out = Quantized {
        values: [0; 1024],
        exponents: Vec::new(),
        most: Vec::new(),
    };
    let mut last = 0usize;
    for offset in [10, 0, -20] {
        q.at(offset, &mut out);
        let nonzero = out.values.iter().filter(|&&v| v != 0).count();
        assert!(nonzero > last, "{offset}");
        last = nonzero;
    }
}
