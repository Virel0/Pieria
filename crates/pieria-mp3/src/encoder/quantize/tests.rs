use super::*;
use crate::encoder::granule::{Bands, short_place};
use crate::encoder::psycho::{LONG, SHORT, model};
use crate::scalefactors::ScaleFactors;
use crate::side::Granule;
use crate::spectrum::{Bands as Layout, dequantize};
use crate::tables::scale::LONG_EDGES;

/// Lines like a granule of music: falling with frequency, a few strong partials.
fn lines(seed: u32) -> [f32; 576] {
    let mut x = seed.wrapping_mul(2_654_435_761).max(1);
    std::array::from_fn(|i| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        let r = (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
        let partial = if i % 37 == 5 { 0.5 } else { 0.0 };
        (r * 0.05 + partial) * (-(i as f32) / 120.0).exp()
    })
}

/// Decodes `coded` back to lines as the decoder does, from its values and side information.
fn decode(coded: &Coded) -> [f32; 576] {
    let g = Granule {
        global_gain: coded.global_gain,
        block_type: coded.block_type,
        subblock_gain: coded.subblock_gain,
        preflag: coded.preflag,
        scalefac_scale: coded.scalefac_scale,
        ..Granule::default()
    };
    let sf = ScaleFactors {
        long: coded.long,
        short: coded.short,
        preflag: false,
    };
    let mut out = [0.0f32; 576];
    dequantize(&coded.values, 576, &g, &sf, &Layout::of(0), &mut out);
    out
}

fn check(xr: &[f32; 576], bands: &Bands, switched: Option<usize>) {
    let q = Quantizer::new(Input {
        xr: *xr,
        bands: bands.clone(),
        lsf: false,
        edges: &LONG_EDGES[0],
        switched,
    });
    for offset in [-100, -60, -20, 0, 8] {
        let coded = q.at(offset, None);
        let back = decode(&coded);
        let zero = 10f32.powf(0.15 * offset as f32);
        for b in &bands.list {
            let noise: f32 = (b.start..b.end).map(|i| (xr[i] - back[i]).powi(2)).sum();
            // Each band within its allowed noise raised by the offset, with 1.5 dB to spare for
            // the bisection's step.
            let allowed = b.allowed * zero * 1.42;
            assert!(
                noise <= allowed.max(b.energy * 1.0001),
                "{offset} {b:?}: {noise}"
            );
        }
    }
}

#[test]
fn long_bands_keep_their_noise_allowed() {
    let m = model(0);
    for seed in 1..6 {
        let xr = lines(seed);
        let (mut energy, mut allowed) = ([0.0f32; LONG], [0.0f32; LONG]);
        m.long.thresholds(|l| xr[l], &mut energy, &mut allowed);
        let mut list = Vec::new();
        let bands = Bands::long(0, &m.long.ranges, &energy, &allowed, &mut list);
        check(&xr, &bands, None);
    }
}

#[test]
fn short_bands_keep_their_noise_allowed() {
    let m = model(0);
    for seed in 1..6 {
        let windows: [[f32; 192]; 3] = std::array::from_fn(|w| {
            let l = lines(seed * 3 + w as u32);
            std::array::from_fn(|i| l[3 * i] * (w as f32 + 0.5))
        });
        let mut xr = [0.0f32; 576];
        let (mut energy, mut allowed) = ([[0.0f32; SHORT]; 3], [[0.0f32; SHORT]; 3]);
        for w in 0..3 {
            m.short
                .thresholds(|f| windows[w][f], &mut energy[w], &mut allowed[w]);
            for f in 0..192 {
                xr[short_place(0, w, f)] = windows[w][f];
            }
        }
        let mut list = Vec::new();
        let bands = Bands::short(&m.short.ranges, &energy, &allowed, &mut list);
        check(&xr, &bands, Some(36));
    }
}
