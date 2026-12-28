//! Encodes moving pictures and decodes the streams with Pieria's decoder, and with ffmpeg's as a
//! black box, whose frames' checksums `files/make.sh` recorded: every picture must come out as
//! the encoder reconstructed it, and the streams must not depend on the threads.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

mod common;

use std::path::Path;

use common::{decoded, encoded, joined, moving};
use pieria_bits::crc32_ieee;
use pieria_hevcenc::{Rate, Settings};

fn settings(size: [u32; 2], depth: u8, qp: u8, between: u8) -> Settings {
    Settings {
        width: size[0],
        height: size[1],
        bit_depth: depth,
        frame_rate: (1, 1),
        rate: Rate::Quantiser(qp),
        between,
        reconstruction: true,
        sample_aspect_ratio: None,
    }
}

/// Encodes `frames` of `kind` and checks the decoder's frames against the reconstructions.
/// Gives the stream.
fn check(kind: &str, s: Settings, interval: usize, threads: usize, frames: i64) -> Vec<u8> {
    let raw = moving(kind, [s.width, s.height], s.bit_depth, frames);
    let coded = encoded(s, interval, threads, &raw).unwrap();
    assert_eq!(coded.len(), frames as usize);
    let (stream, recon) = joined(&coded);
    let out = decoded(&stream);
    assert_eq!(out.len(), recon.len(), "{kind} {s:?}: frames");
    for (n, (a, b)) in out.iter().zip(&recon).enumerate() {
        let first = a.iter().zip(b).position(|(a, b)| a != b);
        assert!(
            a.len() == b.len() && first.is_none(),
            "{kind} {s:?} every {interval} on {threads}: frame {n} differs at byte {first:?}"
        );
    }
    stream
}

#[test]
fn reconstructions_are_what_ffmpeg_decodes_on_any_number_of_threads() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/decoded.txt");
    let list = std::fs::read_to_string(path).unwrap();
    assert!(list.lines().count() >= 25);
    for line in list.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [kind, numbers @ .., stream_crc, decoded_crc] = &fields[..] else {
            panic!("bad line {line:?}");
        };
        let numbers: Vec<u32> = numbers.iter().map(|n| n.parse().unwrap()).collect();
        let [width, height, bits, qp, interval, between, frames] = numbers[..] else {
            panic!("bad line {line:?}");
        };
        let s = settings([width, height], bits as u8, qp as u8, between as u8);
        let raw = moving(kind, [width, height], bits as u8, i64::from(frames));
        let coded = encoded(s, interval as usize, 1, &raw).unwrap();
        let (stream, frames) = joined(&coded);
        assert!(
            decoded(&stream) == frames,
            "{line}: Pieria's decoder differs"
        );
        for c in &coded {
            let n = c.number as usize;
            let asked = n == 0 || interval > 0 && n.is_multiple_of(interval as usize);
            assert_eq!(c.key, asked, "{line}: picture {n}");
        }
        let crc = |data: &[u8]| format!("{:08x}", crc32_ieee(data));
        assert_eq!(
            [crc(&stream), crc(&frames.concat())],
            [*stream_crc, *decoded_crc],
            "{line}"
        );
        // Where a picture has three rows of coding tree blocks or more, and where it has one.
        if height >= 136 || (width, bits, qp) == (96, 10, 27) {
            for threads in [2, 12] {
                let again = encoded(s, interval as usize, threads, &raw).unwrap();
                assert!(again == coded, "{line} on {threads} threads");
            }
        }
    }
}

#[test]
fn sizes_that_need_a_window_decode_as_reconstructed() {
    for size in [[16, 16], [34, 50], [66, 38], [130, 70], [30, 130]] {
        check("parts", settings(size, 8, 28, 3), 5, 1, 6);
    }
}

#[test]
fn quality_and_size_follow_the_quantiser() {
    let raw = moving("parts", [176, 144], 8, 5);
    let mut last = (usize::MAX, 0);
    for qp in [16, 24, 32, 40] {
        let coded = encoded(settings([176, 144], 8, qp, 1), 0, 2, &raw).unwrap();
        let (stream, frames) = joined(&coded);
        let squares = |(&a, &b): (&u8, &u8)| u64::from(a.abs_diff(b)).pow(2);
        let error: u64 = raw.iter().zip(&frames.concat()).map(squares).sum();
        assert!(stream.len() < last.0 && error > last.1, "QP {qp}");
        // The error of a uniform quantiser of this step, 0.625 * 2^(QP / 6), over 12, is a
        // bound here, as most of the picture is smooth; B pictures are three steps coarser.
        let step = 0.625 * 2f64.powf(f64::from(qp + 3) / 6.0);
        assert!(
            (error as f64) < raw.len() as f64 * (step * step / 12.0 + 1.0),
            "QP {qp}"
        );
        last = (stream.len(), error);
    }
}

#[test]
fn a_long_stream_with_one_key_picture_decodes_to_its_reconstruction() {
    // The order count's low bits start over after 256 pictures, here at every place of a run
    // of B pictures.
    for between in 0..4 {
        let s = settings([32, 32], 8, 30, between);
        let raw = moving("pan", [32, 32], 8, 300);
        let coded = encoded(s, 0, 2, &raw).unwrap();
        assert_eq!(coded.iter().filter(|c| c.key).count(), 1);
        let (stream, shown) = joined(&coded);
        assert!(decoded(&stream) == shown, "{between} B pictures");
    }
}
