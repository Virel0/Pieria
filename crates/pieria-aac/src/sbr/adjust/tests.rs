use super::*;
use crate::Decoder;
use crate::sbr::BandSettings;
use crate::sbr::qmf::{Analysis, LOW, Synthesis};
use pieria_headers::aac::parse_adts;

fn settings(start: u8, stop: u8, crossover: u8, frequency_scale: u8, alter: bool) -> BandSettings {
    BandSettings {
        start,
        stop,
        crossover,
        frequency_scale,
        alter_scale: alter,
        noise_bands: 0,
    }
}

/// Every limiter table in `limiters.txt`, whose gains `sbr_adjust_measure.py` read from
/// ffmpeg and found to fit these edges.
#[test]
fn every_measured_limiter_table() {
    let mut count = 0;
    for line in include_str!("limiters.txt").lines() {
        if line.starts_with('#') {
            continue;
        }
        let (head, list) = line.split_once(':').unwrap();
        let f: Vec<u8> = head.split(' ').map(|v| v.parse().unwrap()).collect();
        let want: Vec<u8> = list
            .split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        let rate = usize::from(f[0]);
        let bands = Bands::new(rate, &settings(f[1], f[2], f[3], f[4], f[5] == 1)).unwrap();
        let patches = Patches::new(rate, &bands).unwrap();
        let got = Limiter::new(&bands, &patches, f[6]);
        assert_eq!(got.edges(), want.as_slice(), "{line}");
        count += 1;
    }
    assert!(count > 1000, "{count}");
}

/// limiter_bands 0: one band over the range.
#[test]
fn one_limiter_band() {
    let bands = Bands::new(6, &settings(8, 8, 0, 2, true)).unwrap();
    let patches = Patches::new(6, &bands).unwrap();
    assert_eq!(Limiter::new(&bands, &patches, 0).edges(), [16, 41]);
    assert_eq!(
        Limiter::new(&bands, &patches, 2).edges(),
        [16, 20, 24, 30, 41]
    );
}

#[test]
fn envelope_energies() {
    assert_eq!(envelope_energy(28, false), (-17.0f32).exp2());
    assert_eq!(envelope_energy(14, true), (-17.0f32).exp2());
}

/// The test stream's envelope values, in 3 dB steps, as `sbr_adjust_measure.py` wrote them.
fn value(frame: usize, envelope: usize, band: usize) -> u8 {
    (8 + (3 * band + 5 * envelope + 7 * frame) % 9) as u8
}

/// The cores of `sbr-qmf-core.aac`, with SBR data at a 24000 Hz core, start 8, stop 8: two
/// envelopes a frame across the high-resolution bands, two limiter bands an octave, gains
/// held to -3 dB, smoothing on, noise floors of 30. ffmpeg's output for frames 4 and 5 is
/// `sbr-adjust-ffmpeg.f32`; the copies, scaled here, match it but for SBR's noise.
#[test]
fn a_frame_matches_ffmpeg() {
    let data = include_bytes!("../../../tests/files/sbr-qmf-core.aac");
    let mut decoder = Decoder::from_adts(&parse_adts(data).unwrap()).unwrap();
    let mut core = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (block, used) = decoder.decode_adts(&data[at..]).unwrap();
        core.extend_from_slice(block.channel(0).unwrap());
        at += used;
    }
    let want: Vec<f32> = include_bytes!("../../../tests/files/sbr-adjust-ffmpeg.f32")
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    let bands = Bands::new(6, &settings(8, 8, 0, 2, true)).unwrap();
    let patches = Patches::new(6, &bands).unwrap();
    let mut adjuster = Adjuster::new(
        &bands,
        &patches,
        AdjustSettings {
            limiter_bands: 2,
            limiter_gains: 0,
            interpolation: true,
            smoothing: true,
        },
    );
    let (kx, k2) = (bands.first(), bands.end());
    let nbands = bands.high().len() - 1;
    let mut analysis = Analysis::new();
    let mut synthesis = Synthesis::new();
    let mut low = [[Complex::default(); LOW]; SLOTS];
    let mut all = [[Complex::default(); SUBBANDS]; SLOTS];
    let mut out = vec![0.0f32; 2048];
    let (mut largest, mut peak) = (0.0f32, 0.0f32);
    for (f, frame) in core.chunks(1024).enumerate().take(6) {
        analysis.frame(frame, &mut low);
        for (to, from) in all.iter_mut().zip(&low) {
            *to = [Complex::default(); SUBBANDS];
            to[..usize::from(kx)].copy_from_slice(&from[..usize::from(kx)]);
            for t in kx..k2 {
                if let Some(s) = patches.source(t) {
                    to[usize::from(t)] = from[usize::from(s)];
                }
            }
        }
        let energies: Vec<Vec<f32>> = (0..2)
            .map(|e| {
                (0..nbands)
                    .map(|b| envelope_energy(value(f, e, b), true))
                    .collect()
            })
            .collect();
        let envelopes = [
            Envelope {
                slots: 0..16,
                high_resolution: true,
                energies: &energies[0],
            },
            Envelope {
                slots: 16..32,
                high_resolution: true,
                energies: &energies[1],
            },
        ];
        adjuster.frame(&mut all, &envelopes);
        synthesis.frame(&all, &mut out);
        if f >= 4 {
            for (a, b) in out.iter().zip(&want[(f - 4) * 2048..]) {
                largest = largest.max((a - b).abs());
                peak = peak.max(b.abs());
            }
        }
    }
    assert!(peak > 5e-3, "{peak}");
    assert!(
        largest < 3e-4 * peak,
        "largest difference {largest} of a peak {peak}"
    );
}
