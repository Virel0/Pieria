//! Decodes the files `tests/files/make.sh` made with ffmpeg's DTS encoder and the crate's frame
//! writer, and compares the audio with ffmpeg's decode of them, sampled in
//! `tests/files/reference.txt`. The two agree to within about 3e-6, but for the perfect
//! reconstruction filter, where ffmpeg's output strays from the printed filter's by up to 2e-5
//! (`docs/observations/dts-decoding.md`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::{Error, Limits};
use pieria_dts::{Decoder, Layout, Options};

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// A whole stream decoded: each channel's samples, the layout, the rate and the frame count.
struct Decoded {
    channels: Vec<Vec<f32>>,
    layout: Layout,
    sample_rate: u32,
    frames: usize,
}

/// Decodes `frames`, each a slice holding one or more whole frames.
fn decode_all<'a>(frames: impl IntoIterator<Item = &'a [u8]>, options: Options) -> Decoded {
    let mut decoder = Decoder::new(options);
    let mut out: Option<Decoded> = None;
    for data in frames {
        let mut at = 0;
        while at < data.len() {
            let (frame, len) = decoder.decode(&data[at..]).unwrap();
            let d = out.get_or_insert_with(|| Decoded {
                channels: vec![Vec::new(); usize::from(frame.audio.channels)],
                layout: frame.layout,
                sample_rate: frame.audio.sample_rate,
                frames: 0,
            });
            assert_eq!(frame.layout, d.layout);
            assert_eq!(frame.locations, frame.layout.mask());
            for (c, channel) in d.channels.iter_mut().enumerate() {
                channel.extend_from_slice(frame.audio.channel(c).unwrap());
            }
            d.frames += 1;
            at += len;
        }
    }
    out.unwrap()
}

fn decode(data: &[u8]) -> Decoded {
    decode_all([data], Options::default())
}

#[test]
fn matches_ffmpeg() {
    let text = String::from_utf8(bytes("reference.txt")).unwrap();
    let mut decoded = BTreeMap::new();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [name, channel, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let d = decoded
            .entry(name.to_string())
            .or_insert_with(|| decode(&bytes(name)));
        let samples = &d.channels[channel.parse::<usize>().unwrap()];
        // crafted-tools.dts uses the perfect reconstruction filter.
        let perfect = *name == "crafted-tools.dts";
        let tolerance = if perfect { 3e-5 } else { 5e-6 };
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
        // ffmpeg rounds scale factors adjusted by ADJ down to whole numbers, which takes up to
        // 5e-5 off a channel's level.
        let tolerance = if perfect { 2e-4 } else { 1e-4 };
        assert!(
            (ours - want).abs() <= tolerance * want + 1e-7,
            "{line}: RMS {ours}"
        );
        lines += 1;
    }
    // Every channel of every raw file but the one with ADPCM.
    assert_eq!(lines, 52);
}

#[test]
fn layouts_rates_and_lengths() {
    // (file, AMODE, LFE, sample rate, frames, samples a frame): ffmpeg's encoder writes 512
    // a frame, from 0.1 s of input; the writer 2048.
    let files = [
        ("mono.dts", 0, false, 48_000, 10, 512),
        ("stereo-44k.dts", 2, false, 44_100, 9, 512),
        ("stereo-48k.dts", 2, false, 48_000, 10, 512),
        ("stereo-32k.dts", 2, false, 32_000, 7, 512),
        ("quad.dts", 8, false, 48_000, 10, 512),
        ("5.0.dts", 9, false, 48_000, 10, 512),
        ("5.1-768.dts", 9, true, 48_000, 10, 512),
        ("5.1-44k.dts", 9, true, 44_100, 9, 512),
        ("5.1-1509.dts", 9, true, 48_000, 10, 512),
        ("crafted-codes.dts", 9, true, 48_000, 2, 2048),
        ("crafted-books.dts", 9, true, 48_000, 2, 2048),
        ("crafted-tools.dts", 9, true, 48_000, 2, 2048),
    ];
    for (name, amode, lfe, rate, frames, len) in files {
        let d = decode(&bytes(name));
        assert_eq!(
            (d.layout, d.sample_rate, d.frames),
            (Layout { amode, lfe }, rate, frames),
            "{name}"
        );
        assert_eq!(d.channels.len(), d.layout.channels());
        assert!(d.channels.iter().all(|c| c.len() == frames * len));
    }
}

#[test]
fn adpcm_prediction_is_refused() {
    // Its code book isn't in the specification; every frame of this file predicts somewhere.
    let data = bytes("adpcm.dts");
    let size = pieria_headers::dts::parse_core(&data).unwrap().size;
    for frame in data.chunks(size) {
        let err = Decoder::default().decode(frame).unwrap_err();
        assert!(matches!(err, Error::Unsupported { .. }), "{err:?}");
    }
}

#[test]
fn a_damaged_frame_is_an_error_the_next_decodes_after() {
    let data = bytes("5.1-768.dts");
    let size = pieria_headers::dts::parse_core(&data).unwrap().size;
    // The core has no CRC that a decoder tests (5.4.2): a changed bit shows when the fields
    // after it no longer end on the subframe's DSYNC word, or break a rule before that. In the
    // side information that is every bit; in this frame, 398 of its 1010 bytes after the
    // header show a change this way, and a change in a fixed-width sample goes unseen.
    for at in [size + 20, size + 30, size + 60] {
        let mut damaged = data.clone();
        damaged[at] ^= 0x24;
        let mut decoder = Decoder::default();
        assert!(decoder.decode(&damaged).is_ok());
        // Invalid, or a prediction flag set that the encoder left clear.
        let err = decoder.decode(&damaged[size..]).unwrap_err();
        assert!(
            matches!(err, Error::Invalid { .. } | Error::Unsupported { .. }),
            "{at}: {err:?}"
        );
        assert!(decoder.decode(&damaged[2 * size..]).is_ok());
    }
    assert!(matches!(
        Decoder::default().decode(&data[..size - 1]),
        Err(Error::Truncated { .. })
    ));
    assert!(Decoder::default().decode(&data[..3]).is_err());
    assert!(Decoder::default().decode(&[]).is_err());
}

#[test]
fn decoding_is_repeatable_from_any_frame() {
    // The filter banks look back 512 samples, one frame: from the second frame after a fresh
    // start, the output is the same as in a decode from the first.
    let data = bytes("5.1-1509.dts");
    let size = pieria_headers::dts::parse_core(&data).unwrap().size;
    let whole = decode(&data);
    let late = decode(&data[size..]);
    for (a, b) in whole.channels.iter().zip(&late.channels) {
        assert_eq!(a[1024..], b[512..]);
        assert_ne!(a[512..1024], b[..512]);
    }
    let mut decoder = Decoder::default();
    let (first, _) = decoder.decode(&data).unwrap();
    let first = first.audio.samples.to_vec();
    decoder.reset();
    let (again, _) = decoder.decode(&data).unwrap();
    assert_eq!(first, again.audio.samples);
}

/// The frames of a raw stream, one slice each.
fn raw_frames(data: &[u8]) -> Vec<&[u8]> {
    let size = pieria_headers::dts::parse_core(data).unwrap().size;
    data.chunks(size).collect()
}

#[test]
fn dts_in_matroska_mp4_and_mpeg_ts() {
    let limits = Limits::default();
    let raw = bytes("5.1-768.dts");
    let want = decode(&raw).channels;

    let data = bytes("5.1.mkv");
    let mkv = pieria_mkv::read(&data[..], &limits).unwrap();
    let track = &mkv.tracks[0];
    assert_eq!(track.codec_id, "A_DTS");
    let mut frames = Vec::new();
    pieria_mkv::each_frame(&data[..], &mkv, &[track.number], None, &limits, |f| {
        frames.push(f.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(frames.len(), raw_frames(&raw).len());
    let frames: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
    assert_eq!(decode_all(frames, Options::default()).channels, want);

    let data = bytes("5.1.mp4");
    let movie = pieria_mp4::read(&data[..], &limits).unwrap();
    let track = &movie.tracks[0];
    let mut frames = Vec::new();
    pieria_mp4::each_sample(&data[..], &movie, &[track.id], None, &limits, |s| {
        frames.push(s.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let frames: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
    assert_eq!(decode_all(frames, Options::default()).channels, want);

    // A transport stream's PES packets each hold whole frames.
    let data = bytes("5.1.ts");
    let ts = pieria_ts::read(&data[..], &limits).unwrap();
    let payloads = pieria_ts::first_payloads(&data[..], &ts, 1000, &limits).unwrap();
    let audio: Vec<&[u8]> = payloads.iter().map(|p| p.data.as_slice()).collect();
    assert!(!audio.is_empty());
    assert_eq!(decode_all(audio, Options::default()).channels, want);
}

/// Packs (value, bits) fields most significant bit first, padding the last byte with zeros.
fn pack(fields: &[(u64, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut acc, mut held) = (0u128, 0u32);
    for &(value, bits) in fields {
        acc = (acc << bits) | u128::from(value);
        held += bits;
        while held >= 8 {
            held -= 8;
            out.push((acc >> held) as u8);
        }
    }
    if held > 0 {
        out.push((acc << (8 - held)) as u8);
    }
    out
}

/// A DTS-HD extension substream of `size` bytes with one lossless asset, its contents zeros.
fn substream(size: u64) -> Vec<u8> {
    let descriptor = [
        (0, 3),  // asset index
        (0, 3),  // no type, language or text
        (23, 5), // 24 bits
        (12, 4), // 48 kHz
        (5, 8),  // six channels
        (1, 1),  // one-to-one speaker feeds
        (0, 1),  // no embedded stereo
        (0, 1),  // no embedded 5.1
        (0, 1),  // no speaker mask
        (0, 3),  // no remapping
        (0, 1),
        (0, 1),
        (0, 2),      // coding mode 0
        (0x200, 12), // XLL
        (99, 16),
        (0, 1),
        (0, 3),
        (0, 1),
        (0, 1),
    ];
    let bits: u64 = 9 + descriptor.iter().map(|f| u64::from(f.1)).sum::<u64>();
    let len = bits.div_ceil(8);
    let mut fields = vec![
        (0x6458_2025, 32),
        (0, 8),
        (0, 2),
        (0, 1),
        (99, 8), // header size − 1
        (size - 1, 16),
        (1, 1),
        (2, 2),
        (3, 3),
        (0, 1),
        (0, 3),
        (0, 3),
        (1, 1),
        (1, 8),
        (0, 1),
        (99, 16),
        (len - 1, 9),
    ];
    fields.extend_from_slice(&descriptor);
    let mut out = pack(&fields);
    out.resize(usize::try_from(size).unwrap(), 0);
    out
}

#[test]
fn a_dts_hd_substream_is_stepped_over() {
    let raw = bytes("5.1-768.dts");
    let extra = substream(300);
    let mut hd = Vec::new();
    for frame in raw_frames(&raw) {
        hd.extend_from_slice(frame);
        hd.extend_from_slice(&extra);
    }
    let size = raw_frames(&raw)[0].len();
    let mut decoder = Decoder::default();
    let (frame, len) = decoder.decode(&hd).unwrap();
    assert!(frame.substream);
    assert_eq!(len, size + 300);
    assert_eq!(decode(&hd).channels, decode(&raw).channels);
    // A substream alone has no core to decode.
    assert!(matches!(
        Decoder::default().decode(&extra),
        Err(Error::Unsupported { .. })
    ));
}

/// Each frame of `data` with the `bits`-bit header field at bit `at` set to `value`.
fn with_field(data: &[u8], at: usize, bits: usize, value: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for frame in raw_frames(data) {
        let mut frame = frame.to_vec();
        for i in 0..bits {
            let bit = (value >> (bits - 1 - i)) & 1;
            let (byte, shift) = ((at + i) / 8, 7 - (at + i) % 8);
            frame[byte] = frame[byte] & !(1 << shift) | (bit as u8) << shift;
        }
        out.extend_from_slice(&frame);
    }
    out
}

/// Whether `pair` is `(a + b, a − b)` of the channels `a` and `b`, to within float rounding.
fn sum_and_difference(pair: (&[f32], &[f32]), a: &[f32], b: &[f32]) -> bool {
    let close = |x: f32, y: f32| (x - y).abs() < 1e-5;
    a.iter()
        .zip(b)
        .zip(pair.0.iter().zip(pair.1))
        .all(|((&a, &b), (&s, &d))| close(s, a + b) && close(d, a - b))
}

#[test]
fn sum_and_difference_coding() {
    // The filter bank is linear, so a pair decoded as sum and difference (C.3.5) is the sum
    // and difference of the pair decoded plainly: SUMF, then AMODE 3, on a stereo stream.
    let raw = bytes("stereo-48k.dts");
    let plain = decode(&raw).channels;
    for coded in [with_field(&raw, 98, 1, 1), with_field(&raw, 60, 6, 3)] {
        let d = decode(&coded);
        let pair = (d.channels[0].as_slice(), d.channels[1].as_slice());
        assert!(sum_and_difference(pair, &plain[0], &plain[1]));
    }
    // SUMS on the surrounds of 2/2, the third and fourth channels.
    let raw = bytes("quad.dts");
    let plain = decode(&raw).channels;
    let d = decode(&with_field(&raw, 99, 1, 1));
    assert_eq!(d.channels[..2], plain[..2]);
    let pair = (d.channels[2].as_slice(), d.channels[3].as_slice());
    assert!(sum_and_difference(pair, &plain[2], &plain[3]));
}
