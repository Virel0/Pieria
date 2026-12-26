//! The fixed-point core's arithmetic against what ffmpeg's decoder gave for crafted core frames
//! (`docs/observations/dts-fixed-core.md`).

use super::*;
use crate::sample::Sample;
use crate::tables::RMS_7;

#[test]
fn modulation_is_ffmpegs() {
    let mut x = [0; BANDS];
    x[14] = 164_059;
    let want = [
        31057, -21943, -37496, 10939, 40706, 1006, -40411, -12866, 36635, 23617, -29705, -32334,
        20216, 38267, -8986, -40903, -3017, 40018, 14761, -35686, -25234, 28281, 33533, -18440,
        -38945, 7012, 41002, 5021, -39529, -16621, 34652, 26792,
    ];
    assert_eq!(modulate(&x), want);
}

#[test]
fn large_slots_are_modulated_over_4() {
    // The magnitudes sum to 4,238,613, past 2^22: every output is a multiple of 4.
    let mut x = [0; BANDS];
    for (n, v) in [
        (0, 582_103),
        (10, -309_030),
        (15, 5370),
        (16, -479_766),
        (21, 6472),
        (22, -26064),
        (23, -4732),
        (25, 2_825_076),
    ] {
        x[n] = v;
    }
    let want = [
        215464, -338332, 983608, -441492, 277748, 428772, -473436, 724188, -389120, 475524, 456756,
        -672224, 734040, -297400, 290696, 384572, -510324, 855844, -482312, 21432, 504680, -376452,
        736516, -559692, 81440, 492868, -631824, 689928, -311504, 94472, 261572, -799064,
    ];
    assert_eq!(modulate(&x), want);
}

#[test]
fn dequantization_cuts_the_step_to_23_bits() {
    // (index, ABITS, scale factor index, sample): rounding the whole product gives one more.
    for (q, abits, s, want) in [
        (-22, 9, 104, -1_598_875),
        (437, 14, 108, 3_114_548),
        (3, 4, 90, 198_597),
        (9, 8, 38, 265),
    ] {
        assert_eq!(
            i32::dequantize(q, abits, RMS_7[s], 1.0),
            want,
            "{q} {abits} {s}"
        );
    }
}

#[test]
fn vectors_and_lfe_samples_round_as_ffmpeg_does() {
    // HFREQ elements over 16 with scale factor 186209 (index 94), rounded half up.
    let got: Vec<i32> = [-3, -22, 10, 26, 1, 2]
        .iter()
        .map(|&e| i32::vector(e, RMS_7[94]))
        .collect();
    assert_eq!(got, [-34914, -256037, 116381, 302590, 11638, 23276]);
    // Decimated LFE samples, the scale times 0.035 kept to 1/16: 0.035 × 257 × −87 is −782.5.
    for (code, s, want) in [
        (63, 34, 204),
        (-58, 23, -48),
        (-125, 43, -1282),
        (-87, 42, -783),
    ] {
        assert_eq!(i32::lfe(code, RMS_7[s]), want, "{code} {s}");
    }
}

#[test]
fn prediction_rounds_its_sum_once() {
    // 1.125 × 3 = 3.375 and 0.5 × 1 = 0.5 sum to 3.875: 4 more than the residual.
    assert_eq!(i32::predict(10, [9216, 4096, 0, 0], [3, 1, 0, 0]), 14);
    // And it stays within 24 bits.
    assert_eq!(
        i32::predict(8_000_000, [8192, 0, 0, 0], [8_000_000, 0, 0, 0]),
        (1 << 23) - 1
    );
}

#[test]
fn the_lfe_filter_is_ffmpegs() {
    // A decimated sample of 217790 (code 5, scale index 109), then silence.
    let mut lfe = LfeInterpolator::default();
    let mut out = [0; 512];
    let mut decimated = [0; 8];
    decimated[0] = i32::lfe(5, RMS_7[109]);
    assert_eq!(decimated[0], 217_790);
    lfe.run(&decimated, &mut out);
    assert_eq!(
        [out[0], out[100], out[255], out[400]],
        [158, -4537, 163_306, -8432]
    );
}

#[test]
fn samples_past_the_measured_range_are_refused() {
    let mut subbands = Box::new([[[0; BANDS]; crate::subframe::SLOTS]; crate::header::CHANNELS]);
    assert!(decoder::measured(&subbands, 1, 6, false).is_ok());
    // A plain word past 24 bits, though the slot's sum is within 2^24.
    subbands[0][5][3] = -(1 << 23);
    assert!(decoder::measured(&subbands, 1, 6, false).is_err());
    subbands[0][5][3] = (1 << 23) - 1;
    assert!(decoder::measured(&subbands, 1, 6, false).is_ok());
    // A slot summing past 2^24.
    subbands[0][5][4] = (1 << 23) - 1;
    subbands[0][5][5] = 3;
    assert!(decoder::measured(&subbands, 1, 6, false).is_err());
}

#[test]
fn decimated_lfe_samples_are_held_to_24_bits() {
    // Code 127 at the largest scale factor is 36,971,898: ffmpeg's decoder interpolates 2^23 − 1.
    assert_eq!(i32::lfe(127, RMS_7[124]), (1 << 23) - 1);
    assert_eq!(i32::lfe(-128, RMS_7[124]), -(1 << 23));
    assert_eq!(i32::lfe(-128, RMS_7[100]), -1_783_520);
}

#[test]
fn steady_full_scale_lfe_comes_out_as_ffmpegs() {
    // Decimated samples held at 2^23 − 1 for 16 in a row: once the filter is full, 22 of its
    // 64 phases sum to less than full scale, down to 8,387,386, as ffmpeg's decoder gives them;
    // clipping only the output would give 2^23 − 1 throughout.
    let mut lfe = LfeInterpolator::default();
    let decimated = [i32::lfe(127, RMS_7[124]); 16];
    let mut out = [0; 16 * 64];
    lfe.run(&decimated, &mut out);
    let full = &out[8 * 64..9 * 64];
    assert_eq!(full.iter().filter(|&&x| x < (1 << 23) - 1).count(), 22);
    assert_eq!(full.iter().min(), Some(&8_387_386));
    assert!(full.contains(&8_387_590) && full.contains(&8_387_768));
}
