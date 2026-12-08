//! The code for wider instructions against its twin, bit for bit, where this processor has the
//! instructions; elsewhere both are the twin and these check nothing more.

use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::Limits;

use crate::Decoder;
use crate::twins;

/// A sequence of numbers that looks random enough, from `seed`.
fn numbers(seed: u32) -> impl Iterator<Item = u32> {
    let mut x = seed;
    std::iter::repeat_with(move || {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        x
    })
}

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|f| f.to_bits()).collect()
}

#[test]
fn every_packet_of_the_test_files_matches_its_twin() {
    let names = [
        "mono-q0.mka",
        "stereo-q-1.mka",
        "stereo-q5.mka",
        "stereo-q10.mka",
        "stereo-clicks.mka",
        "surround-q3.mka",
        "ffmpeg-native.mka",
    ];
    let limits = Limits::default();
    for name in names {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name);
        let data = std::fs::read(path).unwrap();
        let mkv = pieria_mkv::read(&data[..], &limits).unwrap();
        let track = &mkv.tracks[0];
        let decoder = Decoder::from_codec_private(&track.codec_private, &limits).unwrap();
        let mut packets = 0;
        pieria_mkv::each_frame(&data[..], &mkv, &[track.number], None, &limits, |frame| {
            let (wide, twin) = twins::windowed(&decoder, &frame.data);
            if let Some(wide) = wide {
                let (wide, twin) = (wide.unwrap(), twin.unwrap());
                assert_eq!(bits(&wide), bits(&twin), "{name} packet {packets}");
            }
            packets += 1;
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        assert!(packets > 10, "{name}");
    }
}

#[test]
fn the_transform_matches_its_twin_at_every_size() {
    for seed in 0..64 {
        let mut n = numbers(seed);
        // Coefficients of every size, zero, tiny and huge among them.
        let mut value = || {
            let v = n.next().unwrap_or(0);
            let e = (v >> 24) as i32 % 40 - 30;
            (v as i32 >> 8) as f32 * 2f32.powi(e) / 8_388_608.0
        };
        let input: Vec<f32> = (0..4096).map(|_| value()).collect();
        for size in 0..8 {
            // Every size, and the input cut short of half the block, which is padded.
            for len in [input.len(), 100] {
                let (wide, twin) = twins::imdct(size, &input[..len]);
                if let Some(wide) = wide {
                    assert_eq!(bits(&wide), bits(&twin), "seed {seed}, size {size}, {len}");
                }
            }
        }
    }
}
