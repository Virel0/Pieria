#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_bits::crc32_ieee;
use pieria_core::Error;

use super::{Gain, Info};

/// A version 8 stream header, its checksum before it.
fn stream_header(rest: &[u8]) -> Vec<u8> {
    let mut data = crc32_ieee(rest).to_be_bytes().to_vec();
    data.extend(rest);
    data
}

#[test]
fn version_8s_stream_header() {
    // 300 samples in two bytes, 20 of them silence, 48 kHz, 28 bands, 2 channels, mid and
    // side, 64 frames to a packet.
    let data = stream_header(&[8, 0x82, 0x2C, 20, 0b0011_1011, 0b0001_1011]);
    let info = Info::sv8(&data, 7).unwrap();
    assert_eq!(
        (info.version, info.sample_rate, info.channels),
        (8, 48_000, 2)
    );
    assert_eq!((info.samples, info.silence), (Some(280), 20));
    assert_eq!(
        (info.max_band, info.mid_side, info.packet_frames),
        (28, true, 64)
    );
    let unknown = stream_header(&[8, 0, 0, 0b0011_1011, 0b0001_1011]);
    assert_eq!(Info::sv8(&unknown, 7).unwrap().samples, None);
}

#[test]
fn version_8s_header_is_refused_where_it_cant_be_right() {
    let mut damaged = stream_header(&[8, 0x82, 0x2C, 20, 0b0011_1011, 0b0001_1011]);
    damaged[6] ^= 1;
    let bad = [
        damaged,
        // A rate, a band and a length that there aren't.
        stream_header(&[8, 1, 0, 0b1001_1011, 0b0001_1011]),
        stream_header(&[8, 1, 0, 0b0011_1111, 0b0001_1011]),
        stream_header(&[8, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 1]),
        Vec::new(),
    ];
    for data in bad {
        assert!(matches!(
            Info::sv8(&data, 7),
            Err(Error::Invalid { at: 7, .. })
        ));
    }
    for data in [
        stream_header(&[9, 1, 0, 0b0011_1011, 0b0001_1011]),
        stream_header(&[8, 1, 0, 0b0011_1011, 0b0010_1011]),
    ] {
        assert!(matches!(
            Info::sv8(&data, 7),
            Err(Error::Unsupported { at: 7, .. })
        ));
    }
}

#[test]
fn version_8s_gain_is_told_from_the_loudness_it_states() {
    // 68.32 and 62.82 dB loud, and peaks of 90.308 dB, which is full scale, and none.
    let gain = Gain::sv8(&[1, 0x44, 0x52, 0x5A, 0x4F, 0x3E, 0xD2, 0, 0]);
    assert!((gain.track.unwrap() + 3.5).abs() < 0.01);
    assert!((gain.track_peak.unwrap() - 1.0).abs() < 0.001);
    assert!((gain.album.unwrap() - 2.0).abs() < 0.01);
    assert_eq!(gain.album_peak, None);
    assert_eq!(Gain::sv8(&[2, 1, 1, 1, 1, 1, 1, 1, 1]), Gain::default());
    assert_eq!(Gain::sv8(&[1, 1]), Gain::default());
}
