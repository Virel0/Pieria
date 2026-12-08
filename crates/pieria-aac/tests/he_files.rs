//! Decodes AudioToolbox's HE-AAC files, which `tests/files/make.sh` made, whole through the
//! public path, and compares every sample with ffmpeg's decode of the same file: as ADTS, and
//! as the raw frames MP4 and Matroska carry, behind each form of AudioSpecificConfig that
//! signals SBR, or doesn't (`docs/observations/aac-he-signalling.md`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_aac::{Decoder, extensions};
use pieria_core::Error;
use pieria_headers::aac::{AdtsHeader, SAMPLE_RATES, parse_adts, parse_audio_specific_config};

/// The four files: name, core rate, core channels.
const FILES: [(&str, u32, u8); 4] = [
    ("at-he-mono-44k-chirp", 22_050, 1),
    ("at-he-stereo-48k-clicks", 24_000, 2),
    ("at-he-stereo-32k-noise", 16_000, 2),
    ("at-he-stereo-24k-sine", 12_000, 2),
];

/// Every sample within this share of the peak: the files measured 3.2e-6 at most.
const BOUND: f32 = 1e-5;

fn read(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// The ADTS frames of `data`: each header and its raw frame.
fn frames(data: &[u8]) -> Vec<(AdtsHeader, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let h = parse_adts(&data[at..]).unwrap();
        out.push((h, &data[at + h.header_size..at + h.frame_length]));
        at += h.frame_length;
    }
    out
}

/// Interleaved samples from each frame `decode` gives: rate, channels, samples a channel.
fn run(
    count: usize,
    mut decode: impl FnMut(usize) -> Result<(u32, u8, usize, Vec<f32>), Error>,
) -> (Vec<(u32, u8, usize)>, Vec<f32>) {
    let mut shapes = Vec::new();
    let mut out = Vec::new();
    for i in 0..count {
        let (rate, channels, len, planar) = decode(i).unwrap();
        shapes.push((rate, channels, len));
        let n = usize::from(channels);
        for s in 0..len {
            for c in 0..n {
                out.push(planar[c * len + s]);
            }
        }
    }
    (shapes, out)
}

fn block(decoder: &mut Decoder, frame: &[u8]) -> Result<(u32, u8, usize, Vec<f32>), Error> {
    let b = decoder.decode(frame)?;
    Ok((b.sample_rate, b.channels, b.len, b.samples.to_vec()))
}

/// The largest difference from ffmpeg's decode, as a share of its peak.
fn against_ffmpeg(name: &str, ours: &[f32]) -> f32 {
    let want: Vec<f32> = read(&format!("{name}-ffmpeg.f32"))
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    assert_eq!(ours.len(), want.len(), "{name}");
    let peak = want.iter().fold(0.0f32, |p, v| p.max(v.abs()));
    let largest = ours
        .iter()
        .zip(&want)
        .fold(0.0f32, |d, (a, b)| d.max((a - b).abs()));
    largest / peak
}

#[test]
fn adts_files_match_ffmpeg() {
    for (name, core, channels) in FILES {
        let data = read(&format!("{name}.aac"));
        let frames = frames(&data);
        let mut decoder = Decoder::from_adts(&frames[0].0).unwrap();
        assert_eq!(decoder.output_rate(), None, "{name}");
        let mut at = 0;
        let (shapes, ours) = run(frames.len(), |_| {
            let (b, used) = decoder.decode_adts(&data[at..])?;
            at += used;
            Ok((b.sample_rate, b.channels, b.len, b.samples.to_vec()))
        });
        assert_eq!(decoder.output_rate(), Some(2 * core), "{name}");
        // A mono core decodes to two channels, the same, as ffmpeg decodes it.
        assert!(shapes.iter().all(|s| *s == (2 * core, 2, 2048)), "{name}");
        if channels == 1 {
            assert!(ours.chunks(2).all(|p| p[0] == p[1]), "{name}");
        }
        let largest = against_ffmpeg(name, &ours);
        assert!(largest <= BOUND, "{name}: {largest}");
    }
}

/// An AudioSpecificConfig's bytes from (value, bits) fields.
fn config(fields: &[(u32, u32)]) -> Vec<u8> {
    let mut bits = Vec::new();
    for &(v, n) in fields {
        bits.extend((0..n).rev().map(|i| v >> i & 1 == 1));
    }
    bits.chunks(8)
        .map(|b| {
            b.iter()
                .enumerate()
                .fold(0, |x, (i, &on)| x | u8::from(on) << (7 - i))
        })
        .collect()
}

#[test]
fn raw_frames_match_ffmpeg_behind_every_signal() {
    for (name, core, channels) in FILES {
        let data = read(&format!("{name}.aac"));
        let frames = frames(&data);
        let index = |rate| SAMPLE_RATES.iter().position(|&r| r == rate).unwrap() as u32;
        let (c, o, ch) = (index(core), index(2 * core), u32::from(channels));
        // Implicit (ffmpeg's MP4 and Matroska from ADTS), the sync extension (AudioToolbox's
        // MP4) and the explicit form (object type 5): the same decode as from ADTS.
        for asc in [
            config(&[(2, 5), (c, 4), (ch, 4), (0, 3)]),
            config(&[
                (2, 5),
                (c, 4),
                (ch, 4),
                (0, 3),
                (0x2B7, 11),
                (5, 5),
                (1, 1),
                (o, 4),
            ]),
            config(&[(5, 5), (c, 4), (ch, 4), (o, 4), (2, 5), (0, 3)]),
        ] {
            let mut decoder =
                Decoder::from_config(&parse_audio_specific_config(&asc).unwrap()).unwrap();
            let (shapes, ours) = run(frames.len(), |i| block(&mut decoder, frames[i].1));
            assert!(shapes.iter().all(|s| *s == (2 * core, 2, 2048)), "{name}");
            let largest = against_ffmpeg(name, &ours);
            assert!(largest <= BOUND, "{name} {asc:02x?}: {largest}");
        }
        // The sync extension saying there's no SBR: the core alone, at its rate, the SBR
        // data stepped over.
        let asc = config(&[(2, 5), (c, 4), (ch, 4), (0, 3), (0x2B7, 11), (5, 5), (0, 1)]);
        let mut decoder =
            Decoder::from_config(&parse_audio_specific_config(&asc).unwrap()).unwrap();
        assert_eq!(decoder.output_rate(), Some(core));
        let (shapes, _) = run(frames.len(), |i| block(&mut decoder, frames[i].1));
        assert!(
            shapes.iter().all(|s| *s == (core, channels, 1024)),
            "{name}"
        );
    }
}

#[test]
fn a_mono_core_stays_mono_where_the_config_says_no_parametric_stereo() {
    let (name, core, _) = FILES[0];
    let data = read(&format!("{name}.aac"));
    let frames = frames(&data);
    // Mono at 22050, SBR to 44100, then PS's extension saying no.
    let asc = config(&[
        (2, 5),
        (7, 4),
        (1, 4),
        (0, 3),
        (0x2B7, 11),
        (5, 5),
        (1, 1),
        (4, 4),
    ]);
    let with = config(&[
        (2, 5),
        (7, 4),
        (1, 4),
        (0, 3),
        (0x2B7, 11),
        (5, 5),
        (1, 1),
        (4, 4),
        (0x548, 11),
        (0, 1),
    ]);
    let mut stereo = Decoder::from_config(&parse_audio_specific_config(&asc).unwrap()).unwrap();
    let mut mono = Decoder::from_config(&parse_audio_specific_config(&with).unwrap()).unwrap();
    for (_, frame) in &frames {
        let two = stereo.decode(frame).unwrap().samples.to_vec();
        let one = mono.decode(frame).unwrap();
        assert_eq!(
            (one.sample_rate, one.channels, one.len),
            (2 * core, 1, 2048)
        );
        assert_eq!(one.samples, &two[..2048]);
    }
}

#[test]
fn parametric_stereo_matches_ffmpeg() {
    let name = "at-hev2-stereo-44k-sine";
    let data = read(&format!("{name}.aac"));
    let v2 = frames(&data);
    // Its frames' SBR data carries parametric stereo, from the first.
    let (h, first) = v2[0];
    let found = extensions(h.sample_rate, h.channel_configuration, first).unwrap();
    assert_eq!((found.sbr, found.parametric_stereo), (true, Some(true)));
    let mut decoder = Decoder::from_adts(&h).unwrap();
    let (shapes, ours) = run(v2.len(), |i| block(&mut decoder, v2[i].1));
    assert!(shapes.iter().all(|s| *s == (44_100, 2, 2048)));
    assert!(ours.chunks(2).any(|p| p[0] != p[1]));
    let largest = against_ffmpeg(name, &ours);
    assert!(largest <= BOUND, "{largest}");
    // The same behind a config of the core alone, the sync extensions with parametric
    // stereo's flag set, and HE-AACv2's explicit form (object type 29).
    for asc in [
        config(&[(2, 5), (7, 4), (1, 4), (0, 3)]),
        config(&[
            (2, 5),
            (7, 4),
            (1, 4),
            (0, 3),
            (0x2B7, 11),
            (5, 5),
            (1, 1),
            (4, 4),
            (0x548, 11),
            (1, 1),
        ]),
        config(&[(29, 5), (7, 4), (1, 4), (4, 4), (2, 5), (0, 3)]),
    ] {
        let mut decoder =
            Decoder::from_config(&parse_audio_specific_config(&asc).unwrap()).unwrap();
        let (_, same) = run(v2.len(), |i| block(&mut decoder, v2[i].1));
        assert!(same == ours, "{asc:02x?}");
    }
    // Behind a config whose parametric stereo flag is clear, one channel, as ffmpeg gives it.
    let asc = config(&[
        (2, 5),
        (7, 4),
        (1, 4),
        (0, 3),
        (0x2B7, 11),
        (5, 5),
        (1, 1),
        (4, 4),
        (0x548, 11),
        (0, 1),
    ]);
    let mut decoder = Decoder::from_config(&parse_audio_specific_config(&asc).unwrap()).unwrap();
    let (shapes, mono) = run(v2.len(), |i| block(&mut decoder, v2[i].1));
    assert!(shapes.iter().all(|s| *s == (44_100, 1, 2048)));
    // ffmpeg's decode behind the same config, every fourth sample.
    let want: Vec<f32> = read(&format!("{name}-ps0-ffmpeg.f32"))
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let ours: Vec<f32> = mono.iter().step_by(4).copied().collect();
    assert_eq!(ours.len(), want.len());
    let peak = want.iter().fold(0.0f32, |p, v| p.max(v.abs()));
    let largest = ours
        .iter()
        .zip(&want)
        .fold(0.0f32, |d, (a, b)| d.max((a - b).abs()));
    assert!(peak > 0.1 && largest <= BOUND * peak, "{largest} of {peak}");
    // HE-AAC's mono file carries none.
    let data = read("at-he-mono-44k-chirp.aac");
    let (h, first) = frames(&data)[0];
    let found = extensions(h.sample_rate, h.channel_configuration, first).unwrap();
    assert_eq!((found.sbr, found.parametric_stereo), (true, Some(false)));
}

#[test]
fn a_first_frame_without_sbr_leaves_it_off() {
    // AudioToolbox's LC stereo at 24000 and its HE-AAC with a 24000 core: the LC frame first,
    // as ffmpeg decides, turns SBR off for the stream, and the SBR data after it is stepped
    // over. The other way round, SBR is on.
    let lc = read("at-stereo-24k-sine.aac");
    let he = read("at-he-stereo-48k-clicks.aac");
    let (lc, he) = (frames(&lc), frames(&he));
    let (h, first) = lc[0];
    assert!(
        !extensions(h.sample_rate, h.channel_configuration, first)
            .unwrap()
            .sbr
    );
    let mut decoder = Decoder::from_adts(&h).unwrap();
    for (_, frame) in std::iter::once(&lc[0]).chain(&he) {
        let b = decoder.decode(frame).unwrap();
        assert_eq!((b.sample_rate, b.channels, b.len), (24_000, 2, 1024));
    }
    assert_eq!(decoder.output_rate(), Some(24_000));
    let mut decoder = Decoder::from_adts(&he[0].0).unwrap();
    for (_, frame) in std::iter::once(&he[0]).chain(&lc) {
        let b = decoder.decode(frame).unwrap();
        assert_eq!((b.sample_rate, b.channels, b.len), (48_000, 2, 2048));
    }
}

#[test]
fn parametric_stereo_found_mid_stream_turns_stereo() {
    // AudioToolbox's HE-AACv2 file entered at its fourth frame, past its SBR headers: its SBR
    // data can't be read without one, so the frames give two channels the same, as ffmpeg
    // gives them, at the rate they started with. Header frames after them carry parametric
    // stereo, and the channels part from there, at the same rate.
    let data = read("at-hev2-stereo-44k-sine.aac");
    let v2 = frames(&data);
    let mut decoder = Decoder::from_adts(&v2[3].0).unwrap();
    for (_, frame) in &v2[3..] {
        let b = decoder.decode(frame).unwrap();
        assert_eq!((b.sample_rate, b.channels, b.len), (44_100, 2, 2048));
        assert!(b.samples[..2048] == b.samples[2048..]);
    }
    let mut parted = false;
    for (_, frame) in &v2 {
        let b = decoder.decode(frame).unwrap();
        assert_eq!((b.sample_rate, b.channels, b.len), (44_100, 2, 2048));
        parted |= b.samples[..2048] != b.samples[2048..];
    }
    assert!(parted);
    assert_eq!(decoder.output_rate(), Some(44_100));
    assert_eq!(decoder.refusal(), None);
}
