//! AAC in LATM through the audio jobs, in transport streams and Matroska, against ffmpeg's
//! decode of the same frames: `tests/files/make.sh` made the files, and checked that ffmpeg
//! decodes each to exactly what it decodes the frames' ADTS file to, so that file's decode is
//! the reference here, every sample of it.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, each_block};
use pieria_core::{Error, Limits};
use pieria_probe::Codec;
use pieria_probe::speakers::{C, L, R};

fn here(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

fn aac_files(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-aac/tests/files")
        .join(name)
}

/// A stream decoded whole: its codec, rate, its channels' speakers, and its samples
/// interleaved.
type Decoded = (Codec, u32, Vec<u32>, Vec<f32>);

fn decode(path: PathBuf) -> Result<Decoded, Error> {
    let data = std::fs::read(path).unwrap();
    let mut rate = 0;
    let mut order = Vec::new();
    let mut samples = Vec::new();
    let done = each_block(
        data.as_slice(),
        None,
        &Limits::default(),
        |audio, speakers| {
            let Audio::Float(b) = audio else {
                panic!("AAC decodes to floats")
            };
            assert!(rate == 0 || rate == b.sample_rate, "the rate changed");
            rate = b.sample_rate;
            order = speakers.to_vec();
            for i in 0..b.len {
                for c in 0..usize::from(b.channels) {
                    samples.push(b.channel(c).unwrap()[i]);
                }
            }
            Ok(ControlFlow::Continue(()))
        },
    )?;
    Ok((done.codec, rate, order, samples))
}

fn floats(path: PathBuf) -> Vec<f32> {
    std::fs::read(path)
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

#[test]
fn every_sample_matches_ffmpegs() {
    for (name, reference, rate, speakers) in [
        // Version 1, its config padded, every fourth element, the first two before it, with
        // a CRC, other data and payload lengths two bytes short.
        (
            "latm-he-v1.ts",
            "at-he-stereo-48k-clicks",
            48_000,
            &[L, R][..],
        ),
        // HE-AAC's explicit form, in Matroska.
        (
            "latm-he-explicit.mka",
            "at-he-stereo-48k-clicks",
            48_000,
            &[L, R],
        ),
        // Parametric stereo, frame length type 1.
        (
            "latm-hev2-fixed.ts",
            "at-hev2-stereo-44k-sine",
            44_100,
            &[L, R],
        ),
        // A mono core with SBR, its first element before the first config.
        ("latm-he-mono.ts", "at-he-mono-44k-chirp", 44_100, &[L, R]),
        ("latm-he-mono.mka", "at-he-mono-44k-chirp", 44_100, &[L, R]),
        // AAC LC, version 1.
        ("latm-lc.ts", "latm-lc", 8_000, &[C]),
    ] {
        let want = if reference == "latm-lc" {
            floats(here("latm-lc-ffmpeg.f32"))
        } else {
            floats(aac_files(&format!("{reference}-ffmpeg.f32")))
        };
        let (codec, got_rate, order, got) = decode(here(name)).unwrap();
        assert_eq!(
            (codec, got_rate, order.as_slice()),
            (Codec::AacLatm, rate, speakers),
            "{name}"
        );
        assert_eq!(got.len(), want.len(), "{name}");
        let peak = want.iter().fold(0.0f32, |p, v| p.max(v.abs()));
        let largest = want
            .iter()
            .zip(&got)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(largest <= 1e-5 * peak, "{name}: {largest} of {peak}");
    }
}

#[test]
fn ffmpegs_own_latm_decodes_as_its_adts() {
    // The same frames as aac.ts, ADTS there: ffmpeg decodes all three alike.
    let (_, rate, order, adts) = decode(here("aac.ts")).unwrap();
    for name in ["aac-latm.ts", "aac-latm.mka"] {
        let (codec, got_rate, got_order, got) = decode(here(name)).unwrap();
        assert_eq!(codec, Codec::AacLatm, "{name}");
        assert_eq!((got_rate, &got_order), (rate, &order), "{name}");
        assert!(got == adts, "{name}");
    }
}

#[test]
fn latm_as_dvb_private_data_decodes_as_its_adts() {
    // aac-latm.ts with stream type 0x06, alone and with DVB's AAC descriptor: ffprobe names
    // both aac_latm by their frames, and ffmpeg decodes them as it decodes aac.ts.
    let (_, rate, order, adts) = decode(here("aac.ts")).unwrap();
    for name in ["latm-private.ts", "latm-dvb-aac.ts"] {
        let (codec, got_rate, got_order, got) = decode(here(name)).unwrap();
        assert_eq!(codec, Codec::AacLatm, "{name}");
        assert_eq!((got_rate, &got_order), (rate, &order), "{name}");
        assert!(got == adts, "{name}");
    }
}

#[test]
fn several_subframes_decode_where_ffmpeg_decodes_them() {
    // Two frames to an element: ffmpeg reads the first payload alone and refuses every element
    // whose second is longer than 32 bytes, decoding one frame of this file.
    let (_, _, _, got) = decode(here("latm-subframes.ts")).unwrap();
    assert_eq!(got.len(), 1024 * 2);
}

/// `data` damaged by `edits`, as `tests/files/latm_damage.py` damages it.
fn damaged(data: &[u8], edits: &[&str]) -> Vec<u8> {
    let mut data = data.to_vec();
    let mut dropped = Vec::new();
    for edit in edits {
        let fields: Vec<&str> = edit.split(':').collect();
        match fields[0] {
            "xor" => data[fields[1].parse::<usize>().unwrap()] ^= fields[2].parse::<u8>().unwrap(),
            "set" => {
                let at: usize = fields[1].parse().unwrap();
                for (i, pair) in fields[2].as_bytes().chunks(2).enumerate() {
                    data[at + i] =
                        u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
                }
            }
            _ => dropped.push(fields[1].parse::<usize>().unwrap()),
        }
    }
    dropped.sort_unstable();
    for n in dropped.into_iter().rev() {
        data.drain(n * 188..(n + 1) * 188);
    }
    data
}

/// Each block a stream decodes to, its rate first, and whether the job ended well.
fn blocks(data: &[u8]) -> (Vec<Vec<f32>>, Result<(), Error>) {
    let mut out = Vec::new();
    let done = each_block(data, None, &Limits::default(), |audio, _| {
        let Audio::Float(b) = audio else {
            panic!("AAC decodes to floats")
        };
        let mut samples = vec![b.sample_rate as f32];
        samples.extend_from_slice(b.samples);
        out.push(samples);
        Ok(ControlFlow::Continue(()))
    });
    (out, done.map(|_| ()))
}

/// How many of `got`'s blocks are within 1% of `want`'s peak, sample for sample, of one of
/// `want`'s, as `latm_damage.py` counts ffmpeg's.
fn kept(want: &[Vec<f32>], got: &[Vec<f32>]) -> usize {
    let peak = want
        .iter()
        .flat_map(|b| &b[1..])
        .fold(0.0f32, |p, s| p.max(s.abs()));
    let near = |block: &[f32]| {
        want.iter().any(|w| {
            w.len() == block.len()
                && w[0] == block[0]
                && w.iter()
                    .zip(block)
                    .all(|(a, b)| (a - b).abs() <= 0.01 * peak)
        })
    };
    got.iter().filter(|b| near(b)).count()
}

#[test]
fn damaged_streams_keep_at_least_the_frames_ffmpeg_keeps() {
    // latm-damage.txt: file, how many frames ffmpeg decodes as it decodes them undamaged,
    // then the damage: packets left out, config bits flipped, false sync words, sync words
    // cleared. Pieria must keep at least as many, and end well unless ffmpeg keeps none.
    // Except for three (`docs/observations/aac-latm.md`, "Damage"): a config naming object type
    // 3 (SSR), first and second, whose LC frames ffmpeg decodes and Pieria's decoder refuses;
    // and a first config's rate flipped to 32000 Hz, at which ffmpeg decodes the first 20
    // frames, as Pieria does, but which this count, unlike ffmpeg's, holds against them.
    const UNSETTLED: [&str; 3] = ["xor:595:8", "xor:4918:8", "xor:596:128"];
    let text = std::fs::read_to_string(here("latm-damage.txt")).unwrap();
    let (mut cases, mut unsettled, mut ours_total, mut theirs_total) = (0, 0, 0, 0);
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let (name, theirs): (&str, usize) = (fields[0], fields[1].parse().unwrap());
        let clean = std::fs::read(here(name)).unwrap();
        let (want, done) = blocks(&clean);
        done.unwrap();
        let (got, done) = blocks(&damaged(&clean, &fields[2..]));
        let ours = kept(&want, &got);
        assert!(done.is_ok() || theirs == 0, "{line}: {done:?}");
        if UNSETTLED.contains(&fields[2]) {
            assert!(ours < theirs, "{line}: now settled, with {ours} frames");
            unsettled += 1;
            continue;
        }
        assert!(ours >= theirs, "{line}: {ours} frames");
        (ours_total, theirs_total) = (ours_total + ours, theirs_total + theirs);
        cases += 1;
    }
    assert_eq!((cases, unsettled), (218, 3));
    // Over all of them, Pieria keeps more: it steps over damage ffmpeg decodes behind.
    assert!(
        ours_total > theirs_total,
        "{ours_total} against {theirs_total}"
    );
    eprintln!("frames kept: Pieria {ours_total}, ffmpeg {theirs_total}");
}

#[test]
fn a_stored_config_and_the_elements_differing_in_form_are_one_stream() {
    // The track stores the SBR extension saying there's none; the elements' version 0 configs
    // can't carry it. ffmpeg decodes every frame as it decodes the ADTS file; so does Pieria.
    let (codec, rate, _, got) = decode(here("latm-stored.mka")).unwrap();
    let (_, adts_rate, _, adts) = decode(aac_files("ff-stereo-44k-clicks.aac")).unwrap();
    assert_eq!((codec, rate), (Codec::AacLatm, adts_rate));
    assert!(got == adts);
}

#[test]
fn a_transport_stream_without_a_config_in_its_first_mib_is_unsupported() {
    // aac-latm.ts with both its configs claiming two programs, which neither ffmpeg nor Pieria
    // reads: ffmpeg decodes nothing; the job is refused, for the host to hand to ffmpeg.
    let clean = std::fs::read(here("aac-latm.ts")).unwrap();
    let unread = damaged(&clean, &["xor:594:64", "xor:4917:64"]);
    let (got, done) = blocks(&unread);
    assert!(got.is_empty());
    assert!(matches!(done, Err(Error::Unsupported { .. })), "{done:?}");
    // The config is looked for in the first MiB of the stream's payloads only: found after
    // half a MiB of such packets, it isn't after one and a half.
    for (repeats, found) in [(1 << 19, true), (3 << 19, false)] {
        let mut data = Vec::new();
        while data.len() < repeats {
            data.extend_from_slice(&unread);
        }
        data.extend_from_slice(&clean);
        let (got, done) = blocks(&data);
        if found {
            assert!(done.is_ok() && !got.is_empty(), "{done:?}");
        } else {
            assert!(got.is_empty());
            assert!(matches!(done, Err(Error::Unsupported { .. })), "{done:?}");
        }
    }
}

#[test]
fn a_config_that_changes_is_refused_never_a_shorter_stream() {
    // 8000 Hz, then 16000 Hz: ffmpeg changes rate; an audio job can't, so it's refused for
    // the host to hand to ffmpeg.
    let err = decode(here("latm-change.ts")).unwrap_err();
    assert!(matches!(err, Error::Unsupported { .. }), "{err:?}");
}
