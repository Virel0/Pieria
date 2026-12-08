//! Decodes AudioToolbox's HE-AAC files behind program configurations, in configs and in frames,
//! and compares every sample with ffmpeg's decode of the files without them, which
//! `src/tables/he_program_measure.py` found ffmpeg's decode with them equals
//! (`docs/observations/aac-program-config.md`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_aac::Decoder;
use pieria_core::Error;
use pieria_headers::aac::parse_adts;

/// The files: name, core rate index, whether the core is a pair.
const FILES: [(&str, u32, bool); 3] = [
    ("at-he-stereo-48k-clicks", 6, true),
    ("at-he-mono-44k-chirp", 7, false),
    ("at-hev2-stereo-44k-sine", 7, false),
];

/// Every sample within this share of the peak, as `he_files.rs` holds the files without
/// programs.
const BOUND: f32 = 1e-5;

fn read(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// Bits, most significant first, made bytes; the last padded with zeros.
fn bytes(fields: &[(u32, u32)]) -> Vec<u8> {
    let bits: Vec<bool> = fields
        .iter()
        .flat_map(|&(v, n)| (0..n).rev().map(move |i| v >> i & 1 == 1))
        .collect();
    bits.chunks(8)
        .map(|c| (0..8).fold(0, |b, i| b << 1 | u8::from(c.get(i) == Some(&true))))
        .collect()
}

/// A program configuration's fields after its element type: one front element, a pair or a
/// single, with tag `tag`; nothing else.
fn program_fields(rate: u32, pair: bool, tag: u32) -> Vec<(u32, u32)> {
    vec![
        (0, 4),
        (1, 2),
        (rate, 4),
        (1, 4),
        (0, 4 + 4 + 2 + 3 + 4),
        (0, 3),
        (u32::from(pair), 1),
        (tag, 4),
    ]
}

/// The program as a frame's first element: whole bytes from the frame's start, its comment
/// count 0 included.
fn program(rate: u32, pair: bool, tag: u32) -> Vec<u8> {
    let mut f = vec![(5, 3)];
    f.extend(program_fields(rate, pair, tag));
    let mut out = bytes(&f);
    out.push(0);
    out
}

/// An AudioSpecificConfig: object type `object` (5 the explicit SBR form, to twice the rate),
/// configuration 0, the program.
fn config(object: u32, rate: u32, pair: bool) -> Vec<u8> {
    let mut f = vec![(object, 5), (rate, 4), (0, 4)];
    if object == 5 {
        f.extend([(rate - 3, 4), (2, 5)]);
    }
    f.push((0, 3));
    f.extend(program_fields(rate, pair, 0));
    let mut out = bytes(&f);
    out.push(0);
    out
}

/// The file's ADTS frames, each header and payload.
fn frames(name: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let data = read(&format!("{name}.aac"));
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let h = parse_adts(&data[at..]).unwrap();
        out.push((
            data[at..at + h.header_size].to_vec(),
            data[at + h.header_size..at + h.frame_length].to_vec(),
        ));
        at += h.frame_length;
    }
    out
}

/// An ADTS frame of `header` around `payload`: its length made the payload's, and its channel
/// configuration `configuration` if given.
fn adts(header: &[u8], payload: &[u8], configuration: Option<u8>) -> Vec<u8> {
    let mut h = header.to_vec();
    if let Some(c) = configuration {
        h[2] = (h[2] & 0xFE) | (c >> 2);
        h[3] = (h[3] & 0x3F) | ((c & 3) << 6);
    }
    let length = h.len() + payload.len();
    h[3] = (h[3] & 0xFC) | (length >> 11) as u8;
    h[4] = (length >> 3) as u8;
    h[5] = (h[5] & 0x1F) | ((length & 7) << 5) as u8;
    [h, payload.to_vec()].concat()
}

/// A payload whose first element, a single or a pair at its first bit, takes tag `tag`.
fn retag(payload: &[u8], tag: u8) -> Vec<u8> {
    let mut p = payload.to_vec();
    p[0] = (p[0] & 0xE1) | (tag << 1);
    p
}

/// The interleaved samples of every block, each 2048 samples of two channels at twice the
/// core's rate.
fn interleave(out: &mut Vec<f32>, rate: u32, channels: u8, len: usize, samples: &[f32]) {
    assert_eq!((rate % 2, channels, len), (0, 2, 2048));
    for s in 0..len {
        out.extend([samples[s], samples[len + s]]);
    }
}

/// The largest difference from ffmpeg's decode of the file, as a share of its peak.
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

/// An ADTS stream decoded whole: its interleaved samples, or the first error.
fn decode_adts(stream: &[u8]) -> Result<Vec<f32>, Error> {
    let mut decoder = Decoder::from_adts(&parse_adts(stream)?)?;
    let (mut at, mut out) = (0, Vec::new());
    while at < stream.len() {
        let (b, used) = decoder.decode_adts(&stream[at..])?;
        interleave(&mut out, b.sample_rate, b.channels, b.len, b.samples);
        at += used;
    }
    Ok(out)
}

#[test]
fn programs_in_configs_decode_as_ffmpeg_decodes_them() {
    for (name, rate, pair) in FILES {
        for object in [2, 5] {
            let mut d = Decoder::from_audio_specific_config(&config(object, rate, pair)).unwrap();
            let mut out = Vec::new();
            for (_, payload) in frames(name) {
                let b = d.decode(&payload).unwrap();
                interleave(&mut out, b.sample_rate, b.channels, b.len, b.samples);
            }
            let largest = against_ffmpeg(name, &out);
            assert!(largest <= BOUND, "{name} {object}: {largest}");
            assert_eq!(d.program().unwrap().channels(), 1 + usize::from(pair));
        }
    }
}

#[test]
fn programs_in_frames_decode_as_ffmpeg_decodes_them() {
    for (name, rate, pair) in FILES {
        let frames = frames(name);
        let every: Vec<u8> = frames
            .iter()
            .flat_map(|(h, p)| adts(h, &[program(rate, pair, 0), p.clone()].concat(), Some(0)))
            .collect();
        let first: Vec<u8> = frames
            .iter()
            .enumerate()
            .flat_map(|(i, (h, p))| {
                let p = if i == 0 {
                    [program(rate, pair, 0), p.clone()].concat()
                } else {
                    p.clone()
                };
                adts(h, &p, Some(0))
            })
            .collect();
        // Tag 1 from frame 3 on, by a program there: SBR goes on through it.
        let retagged: Vec<u8> = frames
            .iter()
            .enumerate()
            .flat_map(|(i, (h, p))| {
                let p = match i {
                    0 => [program(rate, pair, 0), p.clone()].concat(),
                    1 | 2 => p.clone(),
                    3 => [program(rate, pair, 1), retag(p, 1)].concat(),
                    _ => retag(p, 1),
                };
                adts(h, &p, Some(0))
            })
            .collect();
        for (form, stream) in [("every", every), ("first", first), ("retagged", retagged)] {
            let largest = against_ffmpeg(name, &decode_adts(&stream).unwrap());
            assert!(largest <= BOUND, "{name} {form}: {largest}");
        }
    }
}

#[test]
fn a_program_in_a_frame_under_a_channel_configuration() {
    for (name, rate, pair) in FILES {
        let frames = frames(name);
        let stream: Vec<u8> = frames
            .iter()
            .enumerate()
            .flat_map(|(i, (h, p))| {
                let p = if i == 3 {
                    [program(rate, pair, 0), p.clone()].concat()
                } else {
                    p.clone()
                };
                adts(h, &p, None)
            })
            .collect();
        let got = decode_adts(&stream);
        if pair {
            // A pair's: ffmpeg's output goes on unchanged, and so does Pieria's.
            let largest = against_ffmpeg(name, &got.unwrap());
            assert!(largest <= BOUND, "{name}: {largest}");
        } else {
            // A mono core's: ffmpeg's samples went wrong for two frames after it, so the stream
            // is refused.
            assert!(
                matches!(got, Err(Error::Unsupported { .. })),
                "{name}: {got:?}"
            );
        }
    }
}

/// A single channel element whose one band is noise of energy 510, which no spectrum holds
/// within its bound, and a fill element that reads as SBR data, then the frame's end: a frame
/// that reads whole and doesn't decode.
fn loud(pair: bool) -> Vec<(u32, u32)> {
    let mut f = vec![(u32::from(pair), 3), (0, 4)];
    if pair {
        f.push((0, 1));
    }
    for _ in 0..1 + usize::from(pair) {
        f.extend([
            (255, 8),
            (0, 1),
            (0, 2),
            (0, 1),
            (1, 6),
            (0, 1),
            (13, 4),
            (1, 5),
        ]);
        f.extend([(511, 9), (0, 3)]);
    }
    f.extend([(6, 3), (2, 4), (0xD0, 8), (0, 8), (7, 3)]);
    f
}

/// Decodes `frames` (header, payload) as ADTS, and checks each block's samples fill its shape:
/// returns what each frame gave, its channels or the error.
fn shapes(frames: &[Vec<u8>]) -> Vec<Result<u8, Error>> {
    let mut decoder = Decoder::from_adts(&parse_adts(&frames[0]).unwrap()).unwrap();
    frames
        .iter()
        .map(|f| {
            decoder.decode_adts(f).map(|(b, _)| {
                assert_eq!(b.samples.len(), b.len * usize::from(b.channels));
                b.channels
            })
        })
        .collect()
}

#[test]
fn a_deciding_frame_that_doesnt_decode_leaves_sbr_undecided() {
    // Configuration 2, frame 0 a program of one single, a single too loud to decode and SBR
    // data: SBR mustn't start for the single, nor the layout stay its.
    let stereo = frames("at-he-stereo-48k-clicks");
    let mut damaged: Vec<Vec<u8>> = stereo.iter().map(|(h, p)| adts(h, p, None)).collect();
    let payload = [program(6, false, 0), bytes(&loud(false))].concat();
    damaged[0] = adts(&stereo[0].0, &payload, None);
    let got = shapes(&damaged);
    assert!(matches!(got[0], Err(Error::Invalid { .. })), "{got:?}");
    assert!(got[1..].iter().all(|r| matches!(r, Ok(2))), "{got:?}");
    // Configuration 0 with a stereo program in every frame, frame 0 damaged the same way: the
    // clean frames after it decode, rather than read as a change under SBR.
    let mut damaged: Vec<Vec<u8>> = stereo
        .iter()
        .map(|(h, p)| adts(h, &[program(6, true, 0), p.clone()].concat(), Some(0)))
        .collect();
    damaged[0] = adts(&stereo[0].0, &payload, Some(0));
    let got = shapes(&damaged);
    assert!(matches!(got[0], Err(Error::Invalid { .. })), "{got:?}");
    assert!(got[1..].iter().all(|r| matches!(r, Ok(2))), "{got:?}");
    // A config's program of one single, frame 0 a program of a pair too loud to decode with
    // SBR data: the mono file's frames after it decode as the config lays them out.
    let mono = frames("at-he-mono-44k-chirp");
    let mut d = Decoder::from_audio_specific_config(&config(2, 7, false)).unwrap();
    let first = [program(7, true, 0), bytes(&loud(true))].concat();
    assert!(matches!(d.decode(&first), Err(Error::Invalid { .. })));
    for (_, payload) in &mono[1..] {
        let b = d.decode(payload).unwrap();
        assert_eq!((b.channels, b.len, b.samples.len()), (2, 2048, 4096));
    }
}

#[test]
fn raw_mono_frames_under_configuration_1_decode_on_through_programs() {
    // Matroska's raw frames under configuration 1 with programs of their single in frames 0
    // and 3: ffmpeg's samples are those without them. In ADTS, whose next header lays the
    // frames out by the configuration again, ffmpeg's went wrong after it, so ADTS refuses.
    for (name, rate, pair) in FILES.into_iter().filter(|f| !f.2) {
        let config = bytes(&[(2, 5), (rate, 4), (1, 4), (0, 3)]);
        let mut d = Decoder::from_audio_specific_config(&config).unwrap();
        let mut out = Vec::new();
        for (i, (_, payload)) in frames(name).iter().enumerate() {
            let p = match i {
                0 | 3 => [program(rate, pair, 0), payload.clone()].concat(),
                _ => payload.clone(),
            };
            let b = d.decode(&p).unwrap();
            interleave(&mut out, b.sample_rate, b.channels, b.len, b.samples);
        }
        let largest = against_ffmpeg(name, &out);
        assert!(largest <= BOUND, "{name}: {largest}");
        let adts_first: Vec<u8> = frames(name)
            .iter()
            .enumerate()
            .flat_map(|(i, (h, p))| match i {
                0 => adts(h, &[program(rate, pair, 0), p.clone()].concat(), None),
                _ => adts(h, p, None),
            })
            .collect();
        assert!(matches!(
            decode_adts(&adts_first),
            Err(Error::Unsupported { .. })
        ));
    }
}
