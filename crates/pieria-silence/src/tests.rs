use super::*;

fn floats(detector: &mut Detector, samples: &[f32], channels: u8) {
    detector.floats(&FloatBlock {
        sample_rate: 8000,
        channels,
        len: samples.len() / usize::from(channels),
        samples,
    });
}

#[test]
fn a_run_long_enough_is_a_silence_from_its_first_quiet_sample() {
    // ffmpeg's: at 8 kHz with d=0.5, 4,000 quiet samples are a silence and 3,999 aren't.
    for (quiet, found) in [(3999, false), (4000, true), (4001, true)] {
        let mut d = Detector::new(0.001, 0.5, 8000).unwrap();
        let mut x = vec![0.5f32; 8000];
        x.extend(vec![0.0005f32; quiet]);
        x.extend(vec![0.5f32; 100]);
        floats(&mut d, &x, 1);
        let want = found.then_some(Silence {
            start: 8000,
            end: 8000 + quiet as u64,
        });
        assert_eq!(d.finish().first().copied(), want, "{quiet}");
    }
}

#[test]
fn the_level_itself_isnt_silent_and_every_channel_must_be_quiet() {
    let mut d = Detector::new(0.001, 0.01, 8000).unwrap();
    floats(&mut d, &[0.001; 200], 1);
    assert!(d.finish().is_empty());
    let mut d = Detector::new(0.001, 0.01, 8000).unwrap();
    // Stereo, interleaved here as two planar halves: left quiet, right loud for the first half.
    let mut planar = vec![0.0f32; 400];
    planar.extend((0..400).map(|i| if i < 200 { 0.5 } else { 0.0 }));
    floats(&mut d, &planar, 2);
    assert_eq!(
        d.finish(),
        [Silence {
            start: 200,
            end: 400
        }]
    );
}

#[test]
fn silence_at_either_end_and_across_blocks() {
    let mut d = Detector::new(0.001, 0.01, 8000).unwrap();
    floats(&mut d, &[0.0; 100], 1);
    floats(&mut d, &[0.5; 50], 1);
    floats(&mut d, &[0.0; 60], 1);
    floats(&mut d, &[0.0; 60], 1);
    assert_eq!(
        d.finish(),
        [
            Silence { start: 0, end: 100 },
            Silence {
                start: 150,
                end: 270
            }
        ]
    );
}

#[test]
fn integers_compare_against_the_level_times_the_largest_value_rounded_down() {
    // ffmpeg's: with 0.001, 16-bit 31 is quiet and 32 isn't (0.001 × 32767 = 32.767); with
    // -50 dB, 102 is and 103 isn't; 32-bit 2,147,482 is and 2,147,483 isn't.
    for (noise, bits, value, quiet) in [
        (0.001, 16, 31, true),
        (0.001, 16, 32, false),
        (noise_level("-50dB").unwrap(), 16, 102, true),
        (noise_level("-50dB").unwrap(), 16, 103, false),
        (0.001, 32, 2_147_482, true),
        (0.001, 32, 2_147_483, false),
        // 24-bit samples are taken as 32-bit ones, moved up by 8.
        (0.001, 24, 8388, true),
        (0.001, 24, 8389, false),
    ] {
        let mut d = Detector::new(noise, 0.01, 8000).unwrap();
        let samples = vec![-value; 100];
        d.integers(&Block {
            sample_rate: 8000,
            bits_per_sample: bits,
            channels: 1,
            len: 100,
            samples: &samples,
        });
        assert_eq!(!d.finish().is_empty(), quiet, "{noise} {bits} {value}");
    }
}

#[test]
fn reads_noise_levels_and_refuses_what_cant_work() {
    assert_eq!(noise_level("0.001"), Some(0.001));
    assert!((noise_level("-60dB").unwrap() - 0.001).abs() < 1e-12);
    assert!(noise_level("loud").is_none() && noise_level("0").is_none());
    assert!(Detector::new(0.001, 0.0001, 8000).is_err());
    assert!(Detector::new(0.0, 1.0, 8000).is_err());
}
