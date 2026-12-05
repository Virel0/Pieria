//! Decodes the E-AC-3 files `tests/files/make.sh` made, with ffmpeg's encoder and with the
//! crate's own frame writer, and compares the audio with ffmpeg's decode of them, sampled in
//! `tests/files/reference-eac3.txt`, as `files.rs` does for AC-3.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::path::Path;

use pieria_ac3::{Decoder, Layout, Options};
use pieria_core::{Error, Limits};
use pieria_headers::ac3::location::{C, L, LFE, LRS_RRS, LS, R, RS};

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// A whole stream decoded: each channel's samples, and what the first frame said.
struct Decoded {
    channels: Vec<Vec<f32>>,
    layout: Layout,
    locations: u16,
    sample_rate: u32,
    frames: usize,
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
            locations: frame.locations,
            sample_rate: frame.audio.sample_rate,
            frames: 0,
        });
        assert_eq!((frame.layout, frame.locations), (d.layout, d.locations));
        for (c, channel) in d.channels.iter_mut().enumerate() {
            channel.extend_from_slice(frame.audio.channel(c).unwrap());
        }
        d.frames += 1;
        at += len;
    }
    out.unwrap()
}

fn options(choice: &str) -> Options {
    let mut o = Options {
        dither: false,
        ..Options::default()
    };
    match choice {
        "default" => {}
        "drc0" => o.dynamic_range = 0.0,
        _ => panic!("unknown choice {choice}"),
    }
    o
}

#[test]
fn matches_ffmpeg() {
    let text = String::from_utf8(bytes("reference-eac3.txt")).unwrap();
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
        let n = picks.len();
        // The writer's streams with the adaptive hybrid transform are loud (an RMS of up to 17)
        // so that every bin has bits; the difference grows with the level.
        let level = rms.parse::<f32>().unwrap().max(1.0);
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * (samples.len() - 1) / (n - 1)];
            let want: f32 = want.parse().unwrap();
            assert!(
                (got - want).abs() < 2e-5 * level,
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
    assert_eq!(lines, 194);
}

#[test]
fn layouts_rates_and_lengths() {
    let fbw = |acmod, lfe| Layout { acmod, lfe }.mask();
    // (file, acmod, LFE, locations, sample rate, frames, samples per frame): 0.15 s each.
    let files = [
        ("mono.eac3", 1, false, fbw(1, false), 48_000, 5, 1536),
        ("mono-lfe.eac3", 1, true, fbw(1, true), 48_000, 5, 1536),
        ("stereo.eac3", 2, false, L | R, 44_100, 5, 1536),
        ("stereo-32k.eac3", 2, false, L | R, 32_000, 4, 1536),
        ("2-1.eac3", 4, false, fbw(4, false), 48_000, 5, 1536),
        ("5.1-44k.eac3", 7, true, fbw(7, true), 44_100, 5, 1536),
        (
            "crafted-1-block.eac3",
            7,
            true,
            fbw(7, true),
            48_000,
            24,
            256,
        ),
        (
            "crafted-2-blocks.eac3",
            7,
            true,
            fbw(7, true),
            48_000,
            12,
            512,
        ),
        (
            "crafted-3-blocks.eac3",
            7,
            true,
            fbw(7, true),
            48_000,
            8,
            768,
        ),
        (
            "crafted-7.1.eac3",
            7,
            true,
            L | C | R | LS | RS | LRS_RRS | LFE,
            48_000,
            5,
            1536,
        ),
        // Enhanced coupling, which ffmpeg doesn't decode, so not in the references.
        ("crafted-ecpl.eac3", 7, true, fbw(7, true), 48_000, 5, 1536),
    ];
    for (name, acmod, lfe, locations, rate, frames, len) in files {
        let d = decode(&bytes(name), Options::default());
        assert_eq!(
            (d.layout, d.locations, d.sample_rate, d.frames),
            (Layout { acmod, lfe }, locations, rate, frames),
            "{name}"
        );
        assert_eq!(
            d.channels.len() as u32,
            pieria_headers::ac3::channel_count(locations)
        );
        assert!(d.channels.iter().all(|c| c.len() == frames * len), "{name}");
    }
}

#[test]
fn the_last_dependent_substream_sets_the_dynamic_range_of_all() {
    // Substream 0 asks for +12 dB and its dependent substream for −6 dB: all eight channels
    // get −6 dB (E.2.8.5).
    let data = bytes("crafted-7.1-dynrng.eac3");
    let plain = decode(&data, options("drc0"));
    let applied = decode(&data, options("default"));
    for (p, a) in plain.channels.iter().zip(&applied.channels) {
        assert!(p.iter().any(|&s| s != 0.0));
        for (x, y) in p.iter().zip(a) {
            assert!((x * 0.5 - y).abs() < 1e-6, "{x} {y}");
        }
    }
}

#[test]
fn a_damaged_substream_is_an_error_the_next_decodes_after() {
    let data = bytes("crafted-7.1.eac3");
    let mut decoder = Decoder::default();
    let (frame, unit) = decoder.decode(&data).unwrap();
    assert_eq!(frame.audio.channels, 8);
    // The dependent substream starts where substream 0 ends.
    let core = u16::from_be_bytes([data[2], data[3]]) as usize & 0x7ff;
    let core = 2 * core + 2;
    assert!(core < unit);
    for at in [100, core + 100] {
        let mut damaged = data.clone();
        damaged[at] ^= 0x10;
        let mut decoder = Decoder::default();
        assert!(matches!(
            decoder.decode(&damaged),
            Err(Error::Invalid { .. })
        ));
        assert!(decoder.decode(&damaged[unit..]).is_ok());
    }
    // A dependent substream cut short leaves the whole unit to be read again.
    assert!(matches!(
        Decoder::default().decode(&data[..unit - 1]),
        Err(Error::Truncated { .. })
    ));
    // A stream that starts with a dependent substream is refused until substream 0 comes.
    let mut decoder = Decoder::default();
    assert!(matches!(
        decoder.decode(&data[core..]),
        Err(Error::Invalid { .. })
    ));
    assert_eq!(decoder.decode(&data[unit..]).unwrap().0.audio.channels, 8);
}

/// Frames from a container, decoded one after another.
fn decode_frames(frames: &[Vec<u8>]) -> Vec<f32> {
    let mut decoder = Decoder::new(options("default"));
    let mut out = Vec::new();
    for data in frames {
        let (frame, len) = decoder.decode(data).unwrap();
        assert_eq!(len, data.len(), "a container frame holds one programme");
        frame.audio.interleave(&mut out);
    }
    out
}

/// A raw stream decoded, interleaved.
fn decode_raw(name: &str) -> Vec<f32> {
    let data = bytes(name);
    let mut decoder = Decoder::new(options("default"));
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        frame.audio.interleave(&mut out);
        at += len;
    }
    out
}

#[test]
fn e_ac3_in_matroska_and_mp4() {
    let limits = Limits::default();
    let data = bytes("7.1.mkv");
    let mkv = pieria_mkv::read(&data[..], &limits).unwrap();
    let track = &mkv.tracks[0];
    assert_eq!(track.codec_id, "A_EAC3");
    let mut frames = Vec::new();
    pieria_mkv::each_frame(&data[..], &mkv, &[track.number], None, &limits, |f| {
        frames.push(f.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let samples = decode_frames(&frames);
    assert_eq!(samples.len(), 5 * 1536 * 8);
    assert_eq!(samples, decode_raw("crafted-7.1.eac3"));

    let data = bytes("5.1-eac3.mp4");
    let movie = pieria_mp4::read(&data[..], &limits).unwrap();
    let track = &movie.tracks[0];
    assert!(track.entries[0].atom(b"dec3").is_some());
    let mut frames = Vec::new();
    pieria_mp4::each_sample(&data[..], &movie, &[track.id], None, &limits, |s| {
        frames.push(s.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(decode_frames(&frames), decode_raw("5.1.eac3"));
}
