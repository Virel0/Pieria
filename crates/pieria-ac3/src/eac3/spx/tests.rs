#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::bits::PADDING;

/// Packs `(value, bits)` fields most significant bit first, then the reader's padding.
fn pack(fields: &[(u32, u32)]) -> Vec<u8> {
    let mut bits = Vec::new();
    for &(value, n) in fields {
        bits.extend((0..n).rev().map(|i| value >> i & 1 == 1));
    }
    bits.resize(bits.len().div_ceil(8) * 8, false);
    let mut bytes: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0, |b, &v| b << 1 | u8::from(v)))
        .collect();
    bytes.extend_from_slice(&[0; PADDING]);
    bytes
}

fn cx(block: usize, acmod: u8, full: usize) -> Context {
    Context {
        block,
        acmod,
        full,
        lfe: false,
        fscod: 0,
    }
}

#[test]
fn reads_the_strategy_and_its_bands() {
    // Stereo, both channels; copy from sub-band 1 (bin 37); spxbegf 3 (sub-band 5, bin 85);
    // spxendf 7 (sub-band 17, bin 229); the default structure: sub-bands 8, 10, 12, 14 and 16
    // join the band before, so the bands are 5, 6, 7-8, 9-10, 11-12, 13-14, 15-16.
    let data = pack(&[(1, 1), (1, 1), (1, 1), (1, 2), (3, 3), (7, 3), (0, 1)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let mut spx = Spx::default();
    spx.strategy(&mut r, &cx(0, 2, 2)).unwrap();
    assert!(spx.in_use && spx.has(0) && spx.has(1) && !spx.has(2));
    assert_eq!(
        (spx.copy, spx.begin, spx.end, spx.begin_bin()),
        (1, 5, 17, 85)
    );
    assert_eq!(spx.sizes[..spx.bands], [12, 12, 24, 24, 24, 24, 24]);
    // A block after the first may keep it (spxstre 0), or send its own structure.
    let data = pack(&[(0, 1)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    spx.strategy(&mut r, &cx(1, 2, 2)).unwrap();
    assert_eq!(spx.bands, 7);
    // Mono needs no chinspx; spxbegf 6 and spxendf 2 give sub-bands 9 to 7: refused.
    let data = pack(&[(1, 1), (1, 1), (0, 2), (6, 3), (2, 3), (0, 1)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    assert!(Spx::default().strategy(&mut r, &cx(1, 1, 1)).is_err());
    // spxbegf 0 (sub-band 2) to spxendf 0 (sub-band 5), each sub-band its own band.
    let data = pack(&[(1, 1), (0, 2), (0, 3), (0, 3), (1, 1), (0, 1), (0, 1)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let mut spx = Spx::default();
    spx.strategy(&mut r, &cx(0, 1, 1)).unwrap();
    assert_eq!(spx.sizes[..spx.bands], [12, 12, 12]);
}

#[test]
fn coordinates_and_blending_follow_e_2_6() {
    // Mono, copy from bin 25, extension from bin 49 (sub-band 2) to 85 (sub-band 5), three
    // bands of 12.
    let data = pack(&[(1, 1), (0, 2), (0, 3), (0, 3), (0, 1)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    let mut spx = Spx::default();
    spx.strategy(&mut r, &cx(0, 1, 1)).unwrap();
    // spxblnd 8 (an offset of 0.25), mstrspxco 1; coordinates (exponent, mantissa): (0, 3),
    // (15, 2), (2, 0).
    let fields = [
        (8, 5),
        (1, 2),
        (0, 4),
        (3, 2),
        (15, 4),
        (2, 2),
        (2, 4),
        (0, 2),
    ];
    let data = pack(&fields);
    let mut r = Bits::new(&data, data.len() - PADDING);
    spx.coordinates(&mut r, &cx(0, 1, 1)).unwrap();
    // (3 + 4)/8 >> 3, then times 32; 2/4 >> 18; 4/8 >> 5.
    let want = [
        7.0 / 8.0 / 8.0 * 32.0,
        0.5 / 262_144.0 * 32.0,
        0.5 / 32.0 * 32.0,
    ];
    for (got, want) in spx.coordinates[0].iter().zip(want) {
        assert!((got - want).abs() < 1e-9, "{got} {want}");
    }
    // Each band's ratio: its middle over bin 85, less 0.25.
    for (band, &(noise, signal)) in spx.blend[0][..3].iter().enumerate() {
        let ratio = ((49.0 + 12.0 * band as f32 + 6.0) / 85.0 - 0.25).clamp(0.0, 1.0);
        assert!(
            (noise - ratio.sqrt()).abs() < 1e-6 && (signal - (1.0 - ratio).sqrt()).abs() < 1e-6
        );
    }
    // A later block reuses them unless spxcoe is set.
    let data = pack(&[(0, 1)]);
    let mut r = Bits::new(&data, data.len() - PADDING);
    spx.coordinates(&mut r, &cx(1, 1, 1)).unwrap();
    assert_eq!(r.position(), 1);
}

#[test]
fn synthesis_copies_wraps_notches_blends_and_scales() {
    let mut spx = Spx::default();
    // Copy from bins 25 to 49 (24 bins), make 49 to 97 in two bands of 24: the second wraps.
    (spx.in_use, spx.channels[0]) = (true, true);
    (spx.copy, spx.begin, spx.end, spx.bands) = (0, 2, 6, 2);
    spx.sizes[..2].copy_from_slice(&[24, 24]);
    spx.coordinates[0][..2].copy_from_slice(&[2.0, 0.5]);
    spx.blend[0][..2].copy_from_slice(&[(0.6, 0.8), (0.0, 1.0)]);
    let mut tc = [0f32; BINS];
    for (bin, v) in tc.iter_mut().enumerate().take(49) {
        *v = bin as f32;
    }
    // Noise of 1 everywhere makes the blend visible.
    spx.synthesize(0, Some(14), &mut tc, &mut || 1.0);
    let rms = ((25..49).map(|v| (v * v) as f32).sum::<f32>() / 24.0).sqrt();
    let notch = [0.5, 0.25, 0.125, 0.25, 0.5];
    // The baseband's last two bins are notched too.
    assert_eq!((tc[47], tc[48]), (47.0 * 0.5, 48.0 * 0.25));
    // Each band's gains: notches at its first three bins, and band 0's last two before band
    // 1's wrap.
    let gain = |band: usize, i: usize| match (band, i) {
        (_, 0..3) => notch[2 + i],
        (0, 22) => notch[0],
        (0, 23) => notch[1],
        _ => 1.0,
    };
    for i in 0..24 {
        let copied = (25 + i) as f32;
        // Band 0: blended with noise scaled by its RMS (taken before the notch), doubled.
        let want = (copied * gain(0, i) * 0.8 + rms * 0.6) * 2.0;
        assert!((tc[49 + i] - want).abs() < 1e-3, "bin {}", 49 + i);
        // Band 1 wrapped back to bin 25: no noise, halved.
        let want = copied * gain(1, i) * 0.5;
        assert!((tc[73 + i] - want).abs() < 1e-3, "bin {}", 73 + i);
    }
    assert!(tc[97..].iter().all(|&v| v == 0.0));
}
