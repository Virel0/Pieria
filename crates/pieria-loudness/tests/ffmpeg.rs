//! Loudness of audio decoded by Pieria's own decoders, against what ffmpeg's `ebur128` filter
//! measured in the same files (`tests/files/make.sh` made both).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_ac3::Decoder;
use pieria_core::Limits;
use pieria_headers::ac3::location::{C, L, LFE, R};
use pieria_loudness::{Loudness, Meter, Role, standard_roles};
use pieria_pcm::Audio;

fn file(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

/// ffmpeg's integrated loudness, loudness range, and true and sample peaks in dB, for `name`.
fn reference(name: &str) -> [f64; 4] {
    let text = String::from_utf8(file("reference.txt")).unwrap();
    let line = text
        .lines()
        .find(|l| l.starts_with(&format!("{name} ")))
        .unwrap();
    let v: Vec<f64> = line
        .split(' ')
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    [v[0], v[1], 20.0 * v[2].log10(), 20.0 * v[3].log10()]
}

/// Within 0.1 LU or dB of ffmpeg on every value, and the range given where ffmpeg's isn't 0.
fn assert_matches(name: &str, measured: &Loudness) {
    let [integrated, range, true_peak, sample_peak] = reference(name);
    let pairs = [
        ("integrated", measured.integrated, integrated),
        ("range", measured.range.or(Some(0.0)), range),
        ("true peak", measured.true_peak, true_peak),
        ("sample peak", measured.sample_peak, sample_peak),
    ];
    for (what, ours, theirs) in pairs {
        let ours = ours.unwrap();
        assert!(
            (ours - theirs).abs() <= 0.1,
            "{name} {what}: {ours} against ffmpeg's {theirs}"
        );
    }
}

#[test]
fn flac_as_ffmpeg_measures_it() {
    let data = file("swell.flac");
    let limits = Limits::default();
    let flac = pieria_flac::read(data.as_slice(), &limits).unwrap();
    let info = flac.info;
    let roles = standard_roles(info.channels);
    let mut meter = Meter::new(info.sample_rate, &roles, &limits).unwrap();
    pieria_flac::each_block(data.as_slice(), &flac, &limits, false, |block| {
        meter.add(block)?;
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let measured = meter.loudness();
    assert!(measured.range.is_some());
    assert_matches("swell.flac", &measured);
}

#[test]
fn float_wav_as_ffmpeg_measures_it() {
    let data = file("float.wav");
    let limits = Limits::default();
    let wav = pieria_pcm::read(data.as_slice(), &limits).unwrap();
    let mut meter = Meter::new(wav.sample_rate, &standard_roles(wav.channels), &limits).unwrap();
    pieria_pcm::each_block(data.as_slice(), &wav, &limits, |audio| {
        match audio {
            Audio::Int(block) => meter.add(block)?,
            Audio::Float(block) => meter.add_float(block)?,
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_matches("float.wav", &meter.loudness());
}

#[test]
fn surround_ac3_as_ffmpeg_measures_it() {
    let data = file("surround.ac3");
    let mut decoder = Decoder::default();
    let mut meter = None;
    let mut at = 0;
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        let meter = meter.get_or_insert_with(|| {
            let roles: Vec<Role> = frame
                .layout
                .locations()
                .map(|place| match place {
                    L | C | R => Role::Front,
                    LFE => Role::Excluded,
                    _ => Role::Surround,
                })
                .collect();
            Meter::new(frame.audio.sample_rate, &roles, &Limits::default()).unwrap()
        });
        meter.add_float(&frame.audio).unwrap();
        at += len;
    }
    assert_matches("surround.ac3", &meter.unwrap().loudness());
}
