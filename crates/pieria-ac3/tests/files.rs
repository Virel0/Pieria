//! Decodes the files `tests/files/make.sh` made with ffmpeg's encoders and compares the audio
//! with ffmpeg's decode of them, sampled in `tests/files/reference.txt`. ffmpeg's float decoder
//! rounds every coefficient down to a multiple of 2^−23 before its transform
//! (`docs/observations/ac3-decoding.md`), which this decoder doesn't, so the two differ by up to
//! about 1e-5 at unity gain; dynamic range gains of up to 16 scale that difference with them.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::path::Path;

use pieria_ac3::{Decoder, Layout, Options};
use pieria_core::Error;

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// A whole file decoded: each channel's samples, the layout, the frame count and `dialnorm`.
struct Decoded {
    channels: Vec<Vec<f32>>,
    layout: Layout,
    sample_rate: u32,
    frames: usize,
    dialnorm: u8,
}

fn decode(data: &[u8], options: Options) -> Decoded {
    let mut decoder = Decoder::new(options);
    let mut at = 0;
    let mut out: Option<Decoded> = None;
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        let d = out.get_or_insert_with(|| Decoded {
            channels: vec![Vec::new(); usize::from(frame.audio.channels)],
            layout: frame.layout,
            sample_rate: frame.audio.sample_rate,
            frames: 0,
            dialnorm: frame.dialnorm,
        });
        assert_eq!(frame.layout, d.layout);
        for (c, channel) in d.channels.iter_mut().enumerate() {
            channel.extend_from_slice(frame.audio.channel(c).unwrap());
        }
        d.frames += 1;
        at += len;
    }
    out.unwrap()
}

/// The options a reference line's choice stands for, dither off as in its copy.
fn options(choice: &str) -> Options {
    let mut o = Options {
        dither: false,
        ..Options::default()
    };
    match choice {
        "default" => {}
        "drc0" => o.dynamic_range = 0.0,
        "drc0.5" => o.dynamic_range = 0.5,
        "heavy" => o.heavy_compression = true,
        _ => panic!("unknown choice {choice}"),
    }
    o
}

#[test]
fn matches_ffmpeg() {
    let text = String::from_utf8(bytes("reference.txt")).unwrap();
    let mut decoded = BTreeMap::new();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [name, choice, channel, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let d = decoded
            .entry((name.to_string(), choice.to_string()))
            .or_insert_with(|| decode(&bytes(name), options(choice)));
        let samples = &d.channels[channel.parse::<usize>().unwrap()];
        let loud = name.starts_with("dynrng") || name.starts_with("compr");
        let tolerance = if loud && *choice != "drc0" {
            2e-4
        } else {
            2e-5
        };
        let n = picks.len();
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * (samples.len() - 1) / (n - 1)];
            let want: f32 = want.parse().unwrap();
            assert!(
                (got - want).abs() < tolerance,
                "{line}: sample {k} is {got}"
            );
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>()
            / samples.len() as f64)
            .sqrt();
        let want: f64 = rms.parse().unwrap();
        assert!(
            (ours - want).abs() <= 1e-4 * want + 1e-7,
            "{line}: RMS {ours}"
        );
        lines += 1;
    }
    // Every file, under each choice, every channel.
    assert_eq!(lines, 204);
}

#[test]
fn layouts_rates_and_lengths() {
    // (file, acmod, LFE, sample rate): five frames each, from 0.15 s of input.
    let files = [
        ("mono.ac3", 1, false, 48_000),
        ("mono-lfe.ac3", 1, true, 48_000),
        ("stereo.ac3", 2, false, 44_100),
        ("stereo-lfe.ac3", 2, true, 48_000),
        ("3-0.ac3", 3, false, 48_000),
        ("2-1.ac3", 4, false, 48_000),
        ("3-1.ac3", 5, false, 48_000),
        ("2-2.ac3", 6, false, 48_000),
        ("3-2.ac3", 7, false, 48_000),
        ("5.1.ac3", 7, true, 48_000),
        ("stereo-32k.ac3", 2, false, 32_000),
        ("5.1-32k-640.ac3", 7, true, 32_000),
    ];
    for (name, acmod, lfe, rate) in files {
        let d = decode(&bytes(name), Options::default());
        assert_eq!(
            (d.layout, d.sample_rate),
            (Layout { acmod, lfe }, rate),
            "{name}"
        );
        assert_eq!(d.channels.len(), d.layout.channels());
        let frames = (rate as usize * 15).div_ceil(100 * 1536) + 1;
        assert!(
            d.frames == frames || d.frames == frames - 1,
            "{name}: {} frames",
            d.frames
        );
        assert!(d.channels.iter().all(|c| c.len() == d.frames * 1536));
    }
}

#[test]
fn dialogue_level_is_reported() {
    assert_eq!(decode(&bytes("mono.ac3"), Options::default()).dialnorm, 27);
    // ffmpeg's default is −31 dB.
    assert_eq!(
        decode(&bytes("stereo.ac3"), Options::default()).dialnorm,
        31
    );
}

#[test]
fn dither_is_small_and_repeatable() {
    for name in ["stereo.ac3", "5.1.ac3", "coupling-0.ac3"] {
        let data = bytes(name);
        let plain = decode(
            &data,
            Options {
                dither: false,
                ..Options::default()
            },
        );
        let dithered = decode(&data, Options::default());
        let again = decode(&data, Options::default());
        let mut largest = 0f32;
        for (a, b) in plain.channels.iter().zip(&dithered.channels) {
            for (x, y) in a.iter().zip(b) {
                largest = largest.max((x - y).abs());
            }
        }
        // Up to 0.01 in these files, as in ffmpeg's decode with dither and without.
        assert!(largest > 0.0 && largest < 0.02, "{name}: {largest}");
        assert_eq!(dithered.channels, again.channels);
    }
    // A frame decodes to the same samples wherever decoding starts: dither starts afresh in
    // each frame, and after a reset the overlap is all that differs, in the first half block.
    let data = bytes("stereo.ac3");
    let whole = decode(&data, Options::default());
    let mut decoder = Decoder::default();
    let (_, first) = decoder.decode(&data).unwrap();
    let mut fresh = Decoder::default();
    let (frame, _) = fresh.decode(&data[first..]).unwrap();
    let left = frame.audio.channel(0).unwrap();
    assert_eq!(&left[256..], &whole.channels[0][1536 + 256..3072]);
}

#[test]
fn a_damaged_frame_is_an_error_the_next_decodes_after() {
    let mut data = bytes("5.1.ac3");
    let mut decoder = Decoder::default();
    let size = decoder.decode(&data).unwrap().1;
    // A bit flipped in the second frame's audio, then in its last 3/8.
    for at in [size + 100, 2 * size - 10] {
        let mut damaged = data.clone();
        damaged[at] ^= 0x10;
        let mut decoder = Decoder::default();
        assert!(decoder.decode(&damaged).is_ok());
        assert!(matches!(
            decoder.decode(&damaged[size..]),
            Err(Error::Invalid { .. })
        ));
        assert!(decoder.decode(&damaged[2 * size..]).is_ok());
    }
    // Cut short, a frame is truncated.
    data.truncate(size - 1);
    assert!(matches!(
        Decoder::default().decode(&data),
        Err(Error::Truncated { .. })
    ));
    assert!(Decoder::default().decode(&[0x0b, 0x77]).is_err());
    assert!(Decoder::default().decode(&[]).is_err());
}

#[test]
fn reserved_versions_are_refused() {
    // E-AC-3 decodes (`tests/eac3.rs`); the bit stream identifications decoders mute, 9, 10
    // and those past 16 (E.1.3.1.6), are refused.
    let mut data = bytes("eac3.eac3");
    assert!(Decoder::default().decode(&data).is_ok());
    for bsid in [9, 10, 17, 31] {
        data[5] = bsid << 3 | data[5] & 7;
        let err = Decoder::default().decode(&data).unwrap_err();
        assert!(matches!(err, Error::Unsupported { .. }), "{err:?}");
    }
}
