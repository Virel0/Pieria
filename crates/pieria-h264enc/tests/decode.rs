//! The encoder's reconstruction against two decoders' output: Pieria's own, run here, and
//! ffmpeg's as a black box, whose frames' checksums `files/make.sh` recorded. The streams must
//! still be the ones it decoded, on any number of threads.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

mod common;

use std::path::Path;

use common::{encoded, moving, shown};
use pieria_bits::crc32_ieee;
use pieria_core::Limits;
use pieria_h264::Decoder;
use pieria_h264enc::{Coded, Rate, Settings};
use pieria_headers::nal::annex_b;

/// The stream `coded` makes and the reconstructions with it, in the order shown.
fn joined(coded: &[Coded]) -> (Vec<u8>, Vec<u8>) {
    let stream = coded.iter().flat_map(|c| c.data.clone()).collect();
    (stream, shown(coded))
}

/// What Pieria's decoder makes of `stream`, as `nv12`; it must find nothing wrong with it.
fn decoded(stream: &[u8]) -> Vec<u8> {
    let mut frames = Vec::new();
    let mut decoder = Decoder::new(&Limits::default());
    let mut sink = |f: &pieria_h264::Frame<'_>| {
        frames.extend_from_slice(f.data);
        Ok(())
    };
    for nal in annex_b(stream) {
        decoder.push(nal, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    let stats = decoder.stats();
    assert_eq!((stats.damaged_slices, stats.concealed_macroblocks), (0, 0));
    frames
}

/// A line of `files/decoded.txt`: the picture and its settings, and the checksums.
struct Case {
    name: String,
    kind: String,
    settings: Settings,
    interval: usize,
    frames: usize,
    crcs: [String; 2],
}

fn cases() -> Vec<Case> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/decoded.txt");
    let list = std::fs::read_to_string(path).unwrap();
    let case = |line: &str| {
        let fields: Vec<&str> = line.split(' ').collect();
        let [
            kind,
            width,
            height,
            quality,
            interval,
            between,
            frames,
            stream,
            decoded,
        ] = fields[..]
        else {
            panic!("bad line {line:?}");
        };
        let numbers: Vec<u64> = quality.split(':').map(|n| n.parse().unwrap()).collect();
        let rate = match numbers[..] {
            [target, most, buffer] => Rate::Bits {
                target,
                most,
                buffer,
            },
            [qp] => Rate::Quantiser(qp as u8),
            _ => panic!("bad line {line:?}"),
        };
        Case {
            name: line.to_string(),
            kind: kind.to_string(),
            settings: Settings {
                width: width.parse().unwrap(),
                height: height.parse().unwrap(),
                frame_rate: (1, 1),
                rate,
                between: between.parse().unwrap(),
                reconstruction: true,
                sample_aspect_ratio: None,
            },
            interval: interval.parse().unwrap(),
            frames: frames.parse().unwrap(),
            crcs: [stream, decoded].map(str::to_string),
        }
    };
    list.lines().map(case).collect()
}

#[test]
fn reconstructions_are_what_decoders_make_on_any_number_of_threads() {
    let cases = cases();
    assert!(cases.len() >= 25);
    for case in cases {
        let (settings, interval, name) = (case.settings, case.interval, &case.name);
        let raw = moving(
            &case.kind,
            settings.width,
            settings.height,
            case.frames as i64,
        );
        let coded = encoded(settings, interval, 1, &raw).unwrap();
        assert_eq!(coded.len(), case.frames);
        for c in &coded {
            let n = c.number as usize;
            let asked = n == 0 || interval > 0 && n.is_multiple_of(interval);
            let cut = case.kind == "cuts" && n.is_multiple_of(9);
            assert_eq!(c.key, asked || cut, "{name}: picture {n}");
        }
        let (stream, reconstruction) = joined(&coded);
        assert!(
            decoded(&stream) == reconstruction,
            "{name}: Pieria's decoder differs"
        );
        let crc = |data: &[u8]| format!("{:08x}", crc32_ieee(data));
        assert_eq!([crc(&stream), crc(&reconstruction)], case.crcs, "{name}");
        for threads in [2, 16] {
            let again = encoded(settings, interval, threads, &raw).unwrap();
            assert!(again == coded, "{name} on {threads} threads");
        }
    }
}

#[test]
fn quality_and_size_follow_the_quantiser() {
    let raw = moving("zoom", 176, 144, 6);
    let mut last = (usize::MAX, 0);
    for qp in [16, 24, 32, 40] {
        let settings = Settings {
            width: 176,
            height: 144,
            frame_rate: (25, 1),
            rate: Rate::Quantiser(qp),
            between: 0,
            reconstruction: true,
            sample_aspect_ratio: None,
        };
        let (stream, frames) = joined(&encoded(settings, 0, 1, &raw).unwrap());
        let error: u64 = raw
            .iter()
            .zip(&frames)
            .map(|(&a, &b)| u64::from(a.abs_diff(b)).pow(2))
            .sum();
        assert!(stream.len() < last.0 && error > last.1, "QP {qp}");
        // The error of a uniform quantiser of this step, 0.625 · 2^(QP / 6), over 12, is a
        // bound here, as most of the picture is smooth.
        let step = 0.625 * 2f64.powf(f64::from(qp) / 6.0);
        assert!((error as f64) < raw.len() as f64 * step * step / 12.0 + raw.len() as f64);
        last = (stream.len(), error);
    }
}

#[test]
fn a_long_stream_with_one_key_picture_decodes_to_its_reconstruction() {
    // `frame_num` starts over after 256 reference pictures and the order count after 128
    // pictures, here twice and more, at every place of a run of B pictures.
    for (between, frames) in [(0, 530), (1, 530), (2, 530), (3, 1060)] {
        let settings = Settings {
            width: 32,
            height: 32,
            frame_rate: (25, 1),
            rate: Rate::Quantiser(30),
            between,
            reconstruction: true,
            sample_aspect_ratio: None,
        };
        let raw = moving("pan", 32, 32, frames);
        let coded = encoded(settings, 0, 2, &raw).unwrap();
        assert_eq!(coded.iter().filter(|c| c.key).count(), 1);
        let (stream, shown) = joined(&coded);
        assert!(decoded(&stream) == shown, "{between} B pictures");
    }
}
