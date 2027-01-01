use pieria_core::audio::Block;
use pieria_probe::speakers::{LS, RS};

use super::*;

const RATE: u32 = 48_000;

fn block(samples: &[f32], channels: u8) -> Audio<'_> {
    Audio::Float(FloatBlock {
        sample_rate: RATE,
        channels,
        len: samples.len() / usize::from(channels),
        samples,
    })
}

#[test]
fn a_passage_is_cut_from_blocks_by_their_times() {
    let ramp: Vec<f32> = (0..96_000).map(|i| i as f32 / 96_000.0).collect();
    let mut take = Take::new(500, 1000);
    let mut flow = ControlFlow::Continue(());
    for (i, piece) in ramp.chunks(1000).enumerate() {
        flow = take.push(&block(piece, 1), &[C], i as i64 * 1000).unwrap();
        if flow.is_break() {
            break;
        }
    }
    assert!(flow.is_break());
    assert_eq!(take.channels[0], ramp[24_000..72_000]);
    let heard = take.heard(&Limits::default()).unwrap().unwrap();
    assert_eq!((heard.from_ms, heard.length_ms), (500, 1000));
    assert_eq!(heard.peak, ramp[71_999]);
    assert_eq!(heard.mix.len(), 8000);
    assert!(heard.centre.is_none(), "mono has only itself");
}

#[test]
fn a_gap_is_left_silent_and_found() {
    let ones = vec![0.5f32; 24_000];
    let mut take = Take::new(0, 2000);
    let _ = take.push(&block(&ones, 1), &[C], 0).unwrap();
    let _ = take.push(&block(&ones, 1), &[C], 48_000).unwrap();
    assert!(take.channels[0][24_000..48_000].iter().all(|&s| s == 0.0));
    let heard = take.heard(&Limits::default()).unwrap().unwrap();
    assert_eq!(heard.length_ms, 1500);
    let found = heard.scan.unwrap().evidence.findings;
    assert!(found.iter().any(misses_sound));
    // A millisecond or two is how times are rounded.
    let short = Finding {
        kind: Kind::TimelineGap,
        channel: None,
        start_ms: 10,
        end_ms: 15,
    };
    assert!(!misses_sound(&short));
}

#[test]
fn the_centre_is_kept_apart_and_the_low_frequencies_left_out() {
    let n = 48_000usize;
    let speakers = [L, R, C, LFE1, LS, RS];
    let tone = |f: f32, level: f32| {
        (0..n).map(move |i| level * (std::f32::consts::TAU * f * i as f32 / RATE as f32).sin())
    };
    let mut samples: Vec<f32> = Vec::new();
    for (f, level) in [
        (0.0, 0.0),
        (0.0, 0.0),
        (1000.0, 0.5),
        (40.0, 1.0),
        (0.0, 0.0),
        (0.0, 0.0),
    ] {
        samples.extend(tone(f, level));
    }
    let mut take = Take::new(0, 1000);
    let _ = take.push(&block(&samples, 6), &speakers, 0).unwrap();
    let heard = take.heard(&Limits::default()).unwrap().unwrap();
    let centre = heard.centre.unwrap();
    let peak = |v: &[f32]| v[1000..7000].iter().fold(0f32, |p, s| p.max(s.abs()));
    assert!((peak(&centre) - 0.5).abs() < 0.01);
    // √2 of it, over what all the weights add up to.
    let expected = 0.5 * 2f32.sqrt() / (2.0 + 2.0 * 2f32.sqrt());
    assert!(
        (peak(&heard.mix) - expected).abs() < 0.01,
        "{}",
        peak(&heard.mix)
    );
    assert!(heard.peak > 0.99, "the low-frequency channel's");
}

#[test]
fn too_little_sound_and_a_change_of_layout_arent_passages() {
    let limits = Limits::default();
    assert!(Take::new(0, 1000).heard(&limits).unwrap().is_none());
    let mut take = Take::new(0, 1000);
    let short = vec![0i32; 20_000];
    let audio = Audio::Int(Block {
        sample_rate: RATE,
        bits_per_sample: 16,
        channels: 1,
        len: short.len(),
        samples: &short,
    });
    let _ = take.push(&audio, &[C], 0).unwrap();
    assert!(take.push(&block(&[0.0; 200], 2), &[L, R], 20_000).is_err());
    assert!(take.heard(&limits).unwrap().is_none());
}

#[test]
fn speech_pauses_and_a_steady_tone_doesnt() {
    let second = likeness::RATE as usize;
    let tone = |i: usize| (i as f32 * 0.9).sin();
    let steady: Vec<f32> = (0..3 * second).map(tone).collect();
    assert_eq!(pauses(&[&steady]), 0.0);
    let syllables: Vec<f32> = (0..3 * second)
        .map(|i| if i / 1000 % 2 == 0 { tone(i) } else { 0.0 })
        .collect();
    assert!((pauses(&[&syllables]) - 0.5).abs() < 0.05);
    assert_eq!(pauses(&[]), 0.0);
}

#[test]
fn a_time_too_far_on_to_count_samples_to_is_refused() {
    let ones = vec![0.5f32; 48_000];
    for (from_ms, at) in [
        (390_000_000_000_000, 390_000_000_000_000 * 48),
        (u64::MAX / 48_000, i64::MAX - 100_000),
        (u64::MAX - 10, i64::MAX),
        (u64::MAX, i64::MIN),
    ] {
        let mut take = Take::new(from_ms, 6000);
        assert!(take.push(&block(&ones, 1), &[C], at).is_err(), "{from_ms}");
        assert!(take.heard(&Limits::default()).unwrap().is_none());
    }
    // A year on is no trouble.
    let year = 365 * 24 * 3_600_000;
    let mut take = Take::new(year, 1000);
    let _ = take.push(&block(&ones, 1), &[C], year as i64 * 48).unwrap();
    let heard = take.heard(&Limits::default()).unwrap().unwrap();
    assert_eq!((heard.sounds_ms, heard.length_ms), (year, 1000));
}
