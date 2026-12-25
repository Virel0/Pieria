//! Tests on a real NVIDIA GPU. Those that need one are ignored by default, as CI has none; run
//! them on a machine with NVIDIA's driver with `cargo test -p pieria-nvenc -- --ignored`.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_nvenc::{Codec, Nvidia, Packet, RateControl, Settings, Tuning, open, open_codec};

fn settings() -> Settings {
    Settings {
        width: 320,
        height: 240,
        frame_rate: [30, 1],
        rate_control: RateControl::ConstantQp(28),
        gop: 5,
        preset: 4,
        tuning: Tuning::HighQuality,
        lookahead: 0,
        adaptive_quantisation: false,
        sample_aspect_ratio: None,
    }
}

/// Picture `n` of a square moving across a grey field.
fn picture(settings: &Settings, n: usize) -> Vec<u8> {
    let (w, h) = (settings.width as usize, settings.height as usize);
    let mut picture = vec![128_u8; w * h * 3 / 2];
    for y in 40..80 {
        for x in (10 + n * 8)..(50 + n * 8) {
            picture[y * w + x] = 235;
        }
    }
    picture
}

/// Twelve pictures of the moving square.
fn encode(settings: Settings) -> Vec<Packet> {
    let mut encoder = open(settings, 0, &Limits::default()).unwrap();
    let mut out = Vec::new();
    for n in 0..12 {
        encoder.push(&picture(&settings, n), &mut out).unwrap();
    }
    encoder.finish(&mut out).unwrap();
    out
}

#[test]
fn opening_without_nvidias_driver_says_it_is_unavailable() {
    // On a machine with the driver this opens a session, which is also right.
    if let Err(e) = Nvidia::open(&settings(), &Limits::default()) {
        assert!(e.unavailable(), "{e}");
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn opens_a_session_with_a_sequence_then_a_picture_parameter_set() {
    let nvidia = Nvidia::open(&settings(), &Limits::default()).unwrap();
    let sets = nvidia.parameter_sets();
    assert!(sets.starts_with(&[0, 0, 0, 1]), "{sets:02x?}");
    assert_eq!(sets[4] & 0x1f, 7, "a sequence parameter set first");
    assert!(
        sets.windows(5)
            .any(|w| w[..4] == [0, 0, 0, 1] && w[4] & 0x1f == 8)
    );
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn frees_each_session_so_many_can_be_opened_in_turn() {
    // Consumer GPUs allow only a few NVENC sessions at once, so a leaked session would make a
    // later open fail.
    for lookahead in 0..20 {
        let settings = Settings {
            lookahead,
            adaptive_quantisation: lookahead % 2 == 1,
            sample_aspect_ratio: None,
            rate_control: RateControl::Vbr(1_000_000),
            ..settings()
        };
        drop(Nvidia::open(&settings, &Limits::default()).unwrap());
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn refuses_a_size_the_driver_refuses_and_frees_what_it_made() {
    // NVENC's H.264 encoder takes no picture this small; the failure must leave nothing open.
    let tiny = Settings {
        width: 2,
        height: 2,
        ..settings()
    };
    for _ in 0..20 {
        let error = Nvidia::open(&tiny, &Limits::default()).err().unwrap();
        assert!(!error.unavailable(), "{error}");
    }
    drop(Nvidia::open(&settings(), &Limits::default()).unwrap());
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn encodes_segments_each_starting_with_an_idr_picture() {
    let packets = encode(settings());
    assert_eq!(packets.len(), 12);
    let idr: Vec<u64> = packets.iter().filter(|p| p.idr).map(|p| p.index).collect();
    assert_eq!(idr, [0, 5, 10]);
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn encodes_with_lookahead_and_adaptive_quantisation_at_a_bitrate() {
    let settings = Settings {
        rate_control: RateControl::Vbr(500_000),
        lookahead: 4,
        adaptive_quantisation: true,
        sample_aspect_ratio: None,
        ..settings()
    };
    let packets = encode(settings);
    let order: Vec<u64> = packets.iter().map(|p| p.index).collect();
    assert_eq!(order, (0..12).collect::<Vec<_>>());
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn sessions_on_one_thread_leave_each_other_alone() {
    // Each session's CUDA context is current only during its own calls, so dropping the first
    // while the second is open, then the second, leaves a third free to open.
    let first = Nvidia::open(&settings(), &Limits::default()).unwrap();
    let second = Nvidia::open(&settings(), &Limits::default()).unwrap();
    drop(first);
    drop(second);
    let third = Nvidia::open(&settings(), &Limits::default()).unwrap();
    assert!(third.parameter_sets().starts_with(&[0, 0, 0, 1]));
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn dropping_an_encoder_mid_segment_with_lookahead_ends_the_stream_first() {
    // The driver still holds the pictures in its lookahead; dropping must end the stream and
    // wait for them before freeing their buffers, or the driver may crash.
    let settings = Settings {
        lookahead: 16,
        ..settings()
    };
    for pictures in [3, 10, 19] {
        let mut encoder = open(settings, 0, &Limits::default()).unwrap();
        let mut out = Vec::new();
        for n in 0..pictures {
            encoder.push(&picture(&settings, n), &mut out).unwrap();
        }
        assert!(out.is_empty(), "held by the lookahead");
        drop(encoder);
    }
    assert_eq!(encode(settings).len(), 12);
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn encoders_on_one_thread_dropped_in_creation_order_leave_a_third_working() {
    let s = settings();
    let mut first = open(s, 0, &Limits::default()).unwrap();
    let mut second = open(s, 0, &Limits::default()).unwrap();
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for n in 0..6 {
        first.push(&picture(&s, n), &mut a).unwrap();
        second.push(&picture(&s, n), &mut b).unwrap();
    }
    first.finish(&mut a).unwrap();
    assert_eq!(a.len(), 6);
    drop(first);
    second.finish(&mut b).unwrap();
    assert_eq!(b.len(), 6);
    assert_eq!(a, b, "the same pictures, the same bytes");
    drop(second);
    let packets = encode(s);
    let idr: Vec<u64> = packets.iter().filter(|p| p.idr).map(|p| p.index).collect();
    assert_eq!(idr, [0, 5, 10]);
}

/// Picture `n` of the moving square as P010: each 8-bit sample in the top bits of 16.
fn picture_p010(settings: &Settings, n: usize) -> Vec<u8> {
    picture(settings, n)
        .into_iter()
        .flat_map(|v| (u16::from(v) << 8).to_le_bytes())
        .collect()
}

/// Twelve pictures of the moving square in `codec`, at constant QP `qp`.
fn encode_codec(codec: Codec, qp: u8) -> Vec<Packet> {
    let s = Settings {
        rate_control: RateControl::ConstantQp(qp),
        ..settings()
    };
    let mut encoder = open_codec(codec, s, 0, &Limits::default()).unwrap();
    assert_eq!(encoder.codec(), codec);
    let mut out = Vec::new();
    for n in 0..12 {
        let picture = if codec.ten_bit() {
            picture_p010(&s, n)
        } else {
            picture(&s, n)
        };
        encoder.push(&picture, &mut out).unwrap();
    }
    encoder.finish(&mut out).unwrap();
    out
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn encodes_h265_and_av1_segments_each_starting_with_a_key_picture() {
    for (codec, qp) in [
        (Codec::Hevc, 28),
        (Codec::Hevc10, 28),
        (Codec::Av1, 120),
        (Codec::Av1_10, 120),
    ] {
        let packets = encode_codec(codec, qp);
        assert_eq!(packets.len(), 12, "{codec:?}");
        let idr: Vec<u64> = packets.iter().filter(|p| p.idr).map(|p| p.index).collect();
        assert_eq!(idr, [0, 5, 10], "{codec:?}");
        let first = &packets[0].bytes;
        if codec.is_av1() {
            assert!(
                first.starts_with(&[0x12, 0x00, 0x0a]),
                "{codec:?}: TD then header"
            );
        } else {
            assert_eq!((first[4] >> 1) & 0x3f, 32, "{codec:?}: a VPS first");
        }
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn frees_each_h265_and_av1_session_so_many_can_be_opened_in_turn() {
    for n in 0..12 {
        let codec = [Codec::Hevc, Codec::Hevc10, Codec::Av1, Codec::Av1_10][n % 4];
        let s = Settings {
            lookahead: (n % 3) as u8 * 4,
            rate_control: RateControl::Cbr(1_000_000),
            ..settings()
        };
        drop(open_codec(codec, s, 0, &Limits::default()).unwrap());
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn refuses_a_size_outside_the_gpus_as_a_setting() {
    // NVENC answers its smallest and largest sizes per codec; 2x2 is below every codec's, so it
    // is a setting refused (exit status 2), not the driver failing.
    let tiny = Settings {
        width: 2,
        height: 2,
        ..settings()
    };
    for codec in [
        Codec::H264,
        Codec::Hevc,
        Codec::Hevc10,
        Codec::Av1,
        Codec::Av1_10,
    ] {
        let error = open_codec(codec, tiny, 0, &Limits::default())
            .err()
            .unwrap();
        assert!(
            matches!(error, pieria_nvenc::Error::Settings(_)),
            "{codec:?}: {error}"
        );
    }
}
