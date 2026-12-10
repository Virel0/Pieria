//! AV1 decoding through NVDEC on a real NVIDIA GPU. The tests that need one are ignored by
//! default, as CI has none; run them on a machine with NVIDIA's driver with
//! `cargo test -p pieria-nvenc -- --ignored --test-threads=1`.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::PathBuf;

use pieria_bits::crc32_ieee;
use pieria_core::Limits;
use pieria_gpu::decode::{DecodeError, Frame};
use pieria_nvenc::Error;
use pieria_nvenc::nvdec::Av1Decoder;

/// A test stream: this crate's (`tests/files/make.sh`), or else `pieria-gpu`'s.
fn test_file(name: &str) -> PathBuf {
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let own = crate_dir.join("tests/files").join(name);
    if own.exists() {
        own
    } else {
        crate_dir.join("../pieria-gpu/tests/files").join(name)
    }
}

/// The CRC-32 of each frame NVDEC decodes from the AV1 stream `name`, in the order it puts them
/// out, each `bytes` long.
fn decoded(name: &str, bytes: usize) -> Result<Vec<u32>, Error> {
    let limits = Limits::default();
    let mut decoder = Av1Decoder::new(0, &limits);
    let data = std::fs::read(test_file(&format!("{name}.obu"))).unwrap();
    let mut crcs = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        assert_eq!(frame.data.len(), bytes);
        crcs.push(crc32_ieee(frame.data));
        Ok(())
    };
    for unit in pieria_headers::av1::temporal_units(&data, &limits).unwrap() {
        decoder.push(unit, &mut sink)?;
    }
    decoder.finish(&mut sink)?;
    Ok(crcs)
}

#[test]
fn decoding_without_nvidias_driver_says_it_is_unavailable() {
    // On a machine with the driver this decodes the stream, which is also right.
    if let Err(e) = decoded("av1-access-256x144", 256 * 144 * 3 / 2) {
        assert!(e.unavailable(), "{e}");
    }
}

/// Each stream's frames must be those ffmpeg's libdav1d decoder puts out without film grain,
/// bit for bit, in its order: 8-bit streams as NV12, 10-bit ones as P010.
#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn decodes_every_av1_frame_as_ffmpeg_does() {
    let small = 256 * 144 * 3 / 2;
    for (name, bytes) in [
        ("av1-access-256x144", small),
        ("av1-cut-256x144", small),
        ("av1-grain10-256x144", small * 2),
        ("av1-superres-256x144", small),
        ("av1-tiles-512x256", 512 * 256 * 3 / 2),
    ] {
        let expected: Vec<u32> = std::fs::read_to_string(test_file(&format!("{name}.crc")))
            .unwrap()
            .lines()
            .map(|line| u32::from_str_radix(line, 16).unwrap())
            .collect();
        assert_eq!(decoded(name, bytes).unwrap(), expected, "{name}");
    }
}

/// NVIDIA's driver decoded frames of odd sizes otherwise than libdav1d, so they are refused
/// before any reaches it.
#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn refuses_av1_of_odd_sizes() {
    for name in ["av1-odd-255x143", "av1-odd-1279x719"] {
        let refused = decoded(name, 0);
        assert!(
            matches!(refused, Err(Error::Decode(DecodeError::Unsupported(_)))),
            "{name}"
        );
    }
}
