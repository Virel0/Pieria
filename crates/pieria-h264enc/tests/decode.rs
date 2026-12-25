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

use common::{encoded, moving};
use pieria_bits::crc32_ieee;
use pieria_core::Limits;
use pieria_h264::Decoder;
use pieria_h264enc::{Coded, Settings};
use pieria_headers::nal::annex_b;

/// The stream `coded` makes and the reconstructions with it.
fn joined(coded: &[Coded]) -> (Vec<u8>, Vec<u8>) {
    let stream = coded.iter().flat_map(|c| c.data.clone()).collect();
    let frames = coded.iter().flat_map(|c| c.reconstruction.clone().unwrap());
    (stream, frames.collect())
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

/// The lines of `files/decoded.txt`: the picture, its numbers, and the checksums.
fn cases() -> Vec<(String, [u32; 5], [String; 2])> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/decoded.txt");
    let list = std::fs::read_to_string(path).unwrap();
    let case = |line: &str| {
        let fields: Vec<&str> = line.split(' ').collect();
        let [kind, numbers @ .., stream, frames] = &fields[..] else {
            panic!("bad line {line:?}");
        };
        let numbers: Vec<u32> = numbers.iter().map(|n| n.parse().unwrap()).collect();
        let crcs = [stream, frames].map(|s| s.to_string());
        (kind.to_string(), numbers.try_into().unwrap(), crcs)
    };
    list.lines().map(case).collect()
}

#[test]
fn reconstructions_are_what_decoders_make_on_any_number_of_threads() {
    let cases = cases();
    assert!(cases.len() >= 15);
    for (kind, numbers, crcs) in cases {
        let [width, height, qp, interval, frames] = numbers;
        let settings = Settings {
            width,
            height,
            frame_rate: (25, 1),
            qp: qp as u8,
            reconstruction: true,
        };
        let raw = moving(&kind, width, height, i64::from(frames));
        let coded = encoded(settings, interval as usize, 1, &raw).unwrap();
        assert_eq!(coded.len(), frames as usize);
        for (n, c) in coded.iter().enumerate() {
            let key = n == 0 || interval > 0 && n % interval as usize == 0;
            assert_eq!(c.key, key);
        }
        let (stream, reconstruction) = joined(&coded);
        let name = format!("{kind} {numbers:?}");
        assert!(
            decoded(&stream) == reconstruction,
            "{name}: Pieria's decoder differs"
        );
        let crc = |data: &[u8]| format!("{:08x}", crc32_ieee(data));
        assert_eq!([crc(&stream), crc(&reconstruction)], crcs, "{name}");
        for threads in [2, 5] {
            let again = encoded(settings, interval as usize, threads, &raw).unwrap();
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
            qp,
            reconstruction: true,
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
