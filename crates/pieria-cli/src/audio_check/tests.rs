use super::*;
use pieria_core::audio::{Block, FloatBlock};

const RATE: u32 = 48_000;

fn mono(samples: &[f32]) -> Audio<'_> {
    Audio::Float(FloatBlock {
        sample_rate: RATE,
        channels: 1,
        len: samples.len(),
        samples,
    })
}

fn scan() -> Scan {
    Scan::new(
        Window {
            start_ms: 0,
            duration_ms: 1000,
        },
        RATE,
        &[0],
    )
    .unwrap()
}

fn events(samples: &[f32], frame: usize) -> Vec<Finding> {
    let mut scan = scan();
    for (index, block) in samples.chunks(frame).enumerate() {
        assert!(
            scan.block(&mono(block), (index * frame) as i64)
                .unwrap()
                .is_continue()
        );
    }
    scan.finish(0).unwrap().evidence.findings
}

#[test]
fn repeated_material_across_decoder_boundaries() {
    for lag in [256, 512, 960, 1024, 1152, 1536, 2048] {
        let mut samples = vec![0.; 45];
        let mut state = 17_u32;
        let pattern: Vec<_> = (0..lag)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state as i32 as f32) / (i32::MAX as f32) * 0.18
            })
            .collect();
        for _ in 0..3 {
            samples.extend_from_slice(&pattern);
        }
        let expected = events(&samples, samples.len());
        assert_eq!(expected.len(), 1);
        assert_eq!(expected[0].kind, Kind::RepeatedAudio);
        assert_eq!(events(&samples, 97), expected);
        assert_eq!(events(&samples, 1), expected);
        samples.truncate(45 + 2 * lag);
        assert!(events(&samples, 129).is_empty());
    }
}

#[test]
fn silence_music_tones_and_short_peaks_are_not_damage() {
    for frequency in [0., 440., 750., 1000.] {
        let samples: Vec<_> = (0..16_384)
            .map(|n| {
                // Include a perfectly periodic quantized tone.
                (((n as f64 * frequency * std::f64::consts::TAU / f64::from(RATE)).sin() * 16_000.)
                    .round()
                    / 32768.) as f32
            })
            .collect();
        assert!(events(&samples, 77).is_empty());
    }
    assert!(events(&[0.99, 1., 1., 1., 0.99], 1).is_empty());
    assert!(events(&[0.2; 5120], 64).is_empty());
}

#[test]
fn abrupt_short_mute_is_distinct_from_a_pause_or_an_edge() {
    let mut samples = vec![0.1; 48];
    samples.extend([0.; 96]);
    samples.extend([0.1; 48]);
    let found = events(&samples, 7);
    assert_eq!(
        found,
        [Finding {
            kind: Kind::Dropout,
            channel: Some(0),
            start_ms: 1,
            end_ms: 3
        }]
    );
    assert!(events(&samples[48..], 48).is_empty());
    assert!(events(&samples[..144], 48).is_empty());
    assert!(events(&[vec![0.1], vec![0.; 12_000], vec![0.1]].concat(), 128).is_empty());
}

#[test]
fn ticks_and_steps_have_quiet_edges() {
    for length in [1, 30] {
        let samples = [vec![0.; 48], vec![0.6; length]].concat();
        let mut clip = samples;
        if length == 1 {
            clip.extend([0.; 8]);
        }
        let findings = events(&clip, 3);
        assert_eq!(
            findings,
            [Finding {
                kind: Kind::Jump,
                channel: Some(0),
                start_ms: 1,
                end_ms: 2
            }]
        );
    }
    assert!(events(&[0., 0., 0., 0., 0., 0.6, -0.4, 0.2, -0.3, 0.1], 1).is_empty());
}

#[test]
fn at_a_clock_jump_reset_waveform_history_and_keep_timestamps() {
    let mut scan = scan();
    for (at, samples) in [(0, [0.; 48]), (480, [0.9; 48]), (240, [0.; 48])] {
        assert!(scan.block(&mono(&samples), at).unwrap().is_continue());
    }
    let report = scan.finish(2).unwrap();
    assert_eq!(report.decoded_frames_with_partial_damage, 2);
    assert_eq!(
        report.evidence.findings,
        [
            Finding {
                kind: Kind::TimelineGap,
                channel: None,
                start_ms: 1,
                end_ms: 10
            },
            Finding {
                kind: Kind::TimelineOverlap,
                channel: None,
                start_ms: 5,
                end_ms: 11
            }
        ]
    );
}

#[test]
fn cap_the_report_and_keep_a_count() {
    let mut scan = scan();
    let samples: Vec<_> = [1., 1., 1., 1., 0.9].repeat(140);
    let _ = scan.block(&mono(&samples), 0).unwrap();
    let report = scan.finish(0).unwrap();
    assert_eq!(report.evidence.findings.len(), 128);
    assert_eq!(
        report.evidence.omitted,
        BTreeMap::from([(Kind::NearFullScale, 12)])
    );
}

#[test]
fn many_peaks_do_not_hide_a_later_mute() {
    let mut samples = [1., 1., 1., 1., 0.9].repeat(140);
    samples.extend([0.1; 48]);
    samples.extend([0.; 480]);
    samples.extend([0.1; 48]);
    let findings = events(&samples, 512);
    assert_eq!(findings.len(), 129);
    assert_eq!(findings.last().unwrap().kind, Kind::Dropout);
}

#[test]
fn last_peak_ends_at_window_boundary_and_uses_original_time() {
    let mut scan = Scan::new(
        Window {
            start_ms: 1000,
            duration_ms: 10,
        },
        RATE,
        &[1, 2],
    )
    .unwrap();
    let samples = [vec![0_i32; 960], vec![-32_768; 960]].concat();
    let block = Audio::Int(Block {
        sample_rate: RATE,
        bits_per_sample: 16,
        channels: 2,
        len: 960,
        samples: &samples,
    });
    assert!(scan.block(&block, 47_760).unwrap().is_break());
    let report = scan.finish(0).unwrap();
    assert_eq!(report.samples_per_channel, 480);
    assert!(report.window_limit_reached);
    assert_eq!(
        report.evidence.findings,
        [Finding {
            kind: Kind::NearFullScale,
            channel: Some(1),
            start_ms: 1000,
            end_ms: 1010
        }]
    );
}

#[test]
fn decline_bad_inputs_and_windows() {
    let window = Window {
        start_ms: 0,
        duration_ms: 10,
    };
    for rate in [0, 7999, 192001] {
        assert!(Scan::new(window, rate, &[1]).is_err());
    }
    for n in [0, 9] {
        assert!(Scan::new(window, RATE, &vec![0; n]).is_err());
    }
    assert!(scan().finish(0).is_err());
    for value in [f32::NAN, f32::INFINITY] {
        assert!(scan().block(&mono(&[value]), 0).is_err());
    }
    assert!(scan().block(&mono(&[0.]), i64::MAX).is_err());
}

#[test]
fn bound_work_even_when_timestamps_overlap_and_stop_at_gaps() {
    let mut budget = scan();
    budget.samples = u64::from(RATE) * 6 * 3600;
    assert!(budget.block(&mono(&[0.]), 0).is_err());

    let mut scan = scan();
    assert!(scan.block(&mono(&[0.; 48]), 0).unwrap().is_continue());
    assert!(
        scan.block(&mono(&[0.; 48]), scan.until as i64 + 10)
            .unwrap()
            .is_break()
    );
    let report = scan.finish(0).unwrap();
    assert!(report.window_limit_reached);
    assert_eq!(report.samples_per_channel, 48);
}

#[test]
fn dropout_tolerates_short_ringing_but_ignores_gradual_fades() {
    for (edge, expected) in [(192, 1), (288, 0)] {
        let mut signal = vec![0.1; 48];
        signal.extend(vec![0.005; edge]);
        signal.extend([0.00005; 480]);
        signal.extend(vec![0.005; edge]);
        signal.extend([0.1; 48]);
        let findings = events(&signal, 23);
        assert_eq!(
            findings.iter().filter(|f| f.kind == Kind::Dropout).count(),
            expected
        );
    }
}

#[test]
fn packet_rounding_does_not_stretch_short_peaks_or_mutes() {
    let mut scan = scan();
    assert!(scan.block(&mono(&[1.0]), 0).unwrap().is_continue());
    assert!(scan.block(&mono(&[1.0, 0.0]), 48).unwrap().is_continue());
    assert!(scan.block(&mono(&[0.2]), 160).unwrap().is_continue());
    assert!(scan.finish(0).unwrap().evidence.findings.is_empty());
}

#[test]
fn imperfect_short_loops_need_longer_evidence_than_exact_replays() {
    let mut state = 23_u32;
    let pattern: Vec<f32> = (0..960)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state as i32 as f32 / i32::MAX as f32 * 0.12
        })
        .collect();
    let mut audio = vec![0.; 17];
    for cycle in 0..7 {
        audio.extend(
            pattern
                .iter()
                .enumerate()
                .map(|(n, x)| x + 0.009 * ((n + cycle * 17) as f32 * 0.11).sin()),
        );
    }
    assert!(events(&audio[..960 * 3], 51).is_empty());
    let hits = events(&audio, 51);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, Kind::RepeatedAudio);
    assert!(hits[0].start_ms <= 2);
    assert_eq!(events(&audio, 1024), hits);
    assert_eq!(events(&audio, 1), hits);
}

#[test]
fn a_loop_that_starts_roughly_is_found_once_it_settles() {
    let mut state = 29_u32;
    let mut noise = |level: f32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state as i32 as f32 / i32::MAX as f32 * level
    };
    // Twice this length isn't a distance that is looked at.
    let pattern: Vec<f32> = (0..1152).map(|_| noise(0.12)).collect();
    // Independent noise in both of two cycles counts twice: about 6 %, then 0.02 %.
    let mut cycles = |count: usize, level: f32| -> Vec<f32> {
        (0..count)
            .flat_map(|_| pattern.iter().map(|x| x + noise(level)).collect::<Vec<_>>())
            .collect()
    };
    let rough = cycles(4, 0.021);
    assert!(events(&rough, 700).is_empty());
    let hits = events(&[rough, cycles(20, 0.001)].concat(), 700);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, Kind::RepeatedAudio);
}

#[test]
fn sustained_tone_pairs_and_unrelated_blocks_are_not_frozen_audio() {
    for (low, high) in [(750., 1500.), (300., 2600.)] {
        let samples: Vec<f32> = (0..24_000)
            .map(|n| {
                let t = n as f64 * std::f64::consts::TAU / f64::from(RATE);
                ((4000. * (t * low).sin() + 3000. * (t * high).sin()).round() / 32768.) as f32
            })
            .collect();
        assert!(events(&samples, 80).is_empty());
    }
    let mut state = 13_u32;
    let samples: Vec<f32> = (0..24_000)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state as i32 as f32 / i32::MAX as f32 * 0.16
        })
        .collect();
    assert!(events(&samples, 64).is_empty());
}
