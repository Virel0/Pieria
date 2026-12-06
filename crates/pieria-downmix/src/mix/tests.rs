use pieria_headers::dts_uhd::channel::{C, L, R};

use super::*;

#[test]
fn sixteen_bits_mix_in_fixed_point_and_hold_at_full_scale() {
    let mix = Downmix::new(&[L, R, C], Layout::Mono, Levels::DEFAULT, true).unwrap();
    let samples = [32767, -32768, 100, 32767, -32768, 100, 32767, -32768, -7];
    let block = Block {
        sample_rate: 8000,
        bits_per_sample: 16,
        channels: 3,
        len: 3,
        samples: &samples,
    };
    let mut out = Vec::new();
    assert_eq!(mix.integers(&block, &mut out), 16);
    // Weights 0.70711, 0.70711, 1 over 2.41421: 9598, 9598 and 13573 32768ths.
    assert_eq!(mix.fixed, [9598, 9598, 13573]);
    assert_eq!(
        out,
        [32767, -32768, (100 * 9598 * 2 - 7 * 13573 + 16384) >> 15]
    );
}

#[test]
fn twenty_four_bits_come_back_as_24() {
    let mix = Downmix::new(&[L, R], Layout::Mono, Levels::DEFAULT, true).unwrap();
    let samples = [8_388_607, 0, 8_388_607, 0];
    let block = Block {
        sample_rate: 8000,
        bits_per_sample: 24,
        channels: 2,
        len: 2,
        samples: &samples,
    };
    let mut out = Vec::new();
    assert_eq!(mix.integers(&block, &mut out), 24);
    assert_eq!(out, [8_388_607, 0]);
}

#[test]
fn refuses_more_outputs_than_inputs_and_unknown_three_channels() {
    assert!(Downmix::new(&[C], Layout::Stereo, Levels::DEFAULT, true).is_err());
    assert!(Downmix::new(&[0, 0, 0], Layout::Stereo, Levels::DEFAULT, true).is_err());
    assert_eq!(
        Downmix::new(&[0; 6], Layout::Stereo, Levels::DEFAULT, true)
            .unwrap()
            .channels(),
        2
    );
}
