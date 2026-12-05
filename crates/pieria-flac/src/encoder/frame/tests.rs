use super::*;
use crate::encoder::header::Header;
use crate::frame::FrameDecoder;
use pieria_core::Limits;
use pieria_headers::flac::StreamInfo;

/// Encodes planar `samples` of `channels` as one frame at `bits` bits with level `level`,
/// decodes it, checks the audio comes back, and gives the frame's channel code.
fn round_trip(samples: &[i32], channels: usize, bits: u8, level: u8) -> u8 {
    let n = samples.len() / channels;
    let header = Header {
        block_size: n as u32,
        sample_rate: 44_100,
        channel_code: 0,
        bits_per_sample: bits,
        number: 3,
    };
    let mut writer = FrameWriter::default();
    let frame = writer
        .encode(samples, &header, &Tools::level(level))
        .to_vec();
    // Depths without a code of their own are left to STREAMINFO.
    let info = StreamInfo {
        min_block_size: 16,
        max_block_size: 65535,
        min_frame_size: None,
        max_frame_size: None,
        sample_rate: 44_100,
        channels: channels as u8,
        bits_per_sample: bits,
        total_samples: None,
        md5: [0; 16],
    };
    let mut decoder = FrameDecoder::new(Some(info), Limits::default());
    let (block, len) = decoder.decode(&frame).unwrap();
    assert_eq!(len, frame.len());
    assert_eq!((block.len, usize::from(block.channels)), (n, channels));
    assert_eq!(block.samples, samples);
    frame[3] >> 4
}

fn tone(n: usize, frequency: f64, amplitude: f64) -> Vec<i32> {
    (0..n)
        .map(|i| {
            (amplitude * (frequency * i as f64 / 44100.0 * std::f64::consts::TAU).sin()) as i32
        })
        .collect()
}

#[test]
fn twin_channels_are_coded_with_a_side_channel() {
    let left = tone(4096, 440.0, 20_000.0);
    let both = [left.clone(), left].concat();
    for level in [0, 1, 2] {
        assert!(
            (8..=10).contains(&round_trip(&both, 2, 16, level)),
            "level {level}"
        );
    }
}

#[test]
fn unrelated_channels_are_coded_as_they_are() {
    let left = tone(4096, 440.0, 30_000.0);
    let right = tone(4096, 3001.0, 30_000.0);
    // A side channel would be as loud as both together.
    assert_eq!(round_trip(&[left, right].concat(), 2, 16, 2), 1);
}

#[test]
fn a_quiet_side_and_a_loud_mid_are_coded_as_mid_and_side() {
    let mid = tone(4096, 440.0, 15_000.0);
    let side = tone(4096, 3001.0, 30.0);
    let left: Vec<i32> = mid.iter().zip(&side).map(|(m, s)| m + s).collect();
    let right: Vec<i32> = mid.iter().zip(&side).map(|(m, s)| m - s).collect();
    assert_eq!(round_trip(&[left, right].concat(), 2, 16, 2), 10);
}

#[test]
fn stereo_at_32_bits_and_more_channels_than_two_are_independent() {
    let left: Vec<i32> = tone(1000, 440.0, 2e9);
    let both = [left.clone(), left].concat();
    assert_eq!(round_trip(&both, 2, 32, 2), 1);
    let six: Vec<i32> = (0..6)
        .flat_map(|c| tone(1000, 300.0 + 100.0 * f64::from(c), 8000.0))
        .collect();
    assert_eq!(round_trip(&six, 6, 24, 2), 5);
    assert_eq!(round_trip(&tone(700, 440.0, 100.0), 1, 8, 2), 0);
}

#[test]
fn every_level_and_depth_decodes_back() {
    for bits in [4u8, 8, 12, 16, 20, 24, 31] {
        let top = f64::from((1u32 << (bits - 1)) - 1);
        let left = tone(1152, 440.0, top * 0.9);
        let right = tone(1152, 660.0, top * 0.5);
        for level in 0..=2 {
            round_trip(&[left.clone(), right.clone()].concat(), 2, bits, level);
        }
    }
}
