use pieria_core::{Limits, Threads};
use pieria_headers::av1::{FrameType, Stream, parse_sequence};

use super::Signal;
use crate::{Encoder, Gop, Picture, Settings};

const SETTINGS: Settings = Settings {
    width: 64,
    height: 36,
    bit_depth: 10,
    quantizer: 120,
};

const HDR: Signal = Signal {
    colour: Some([9, 16, 9]),
    full_range: false,
    chroma_position: 2,
    least_level: 9,
};

fn encoder() -> Encoder {
    Encoder::new(SETTINGS, &Limits::default()).unwrap()
}

/// The sequence header `encoder` writes, read back.
fn header(encoder: &Encoder) -> pieria_headers::av1::SequenceHeader {
    // The OBU's header is one byte and its size, under 128, another.
    parse_sequence(&encoder.sequence_header()[2..]).unwrap()
}

#[test]
fn what_is_said_reads_back_and_nothing_changes_the_header() {
    let plain = encoder();
    let same = encoder().with_signal(Signal::default()).unwrap();
    assert_eq!(same.sequence_header(), plain.sequence_header());

    let said = header(&encoder().with_signal(HDR).unwrap());
    let c = &said.color_config;
    assert!(c.color_description_present && !c.color_range);
    let codes = [
        c.color_primaries,
        c.transfer_characteristics,
        c.matrix_coefficients,
    ];
    assert_eq!((codes, c.chroma_sample_position), ([9, 16, 9], 2));
    assert!(c.high_bitdepth && !c.separate_uv_delta_q);
    assert_eq!(said.operating_points[0].seq_level_idx, 9);

    let full = Signal {
        full_range: true,
        ..Signal::default()
    };
    let full = header(&encoder().with_signal(full).unwrap()).color_config;
    assert!(full.color_range && !full.color_description_present);
}

#[test]
fn a_level_is_only_ever_raised() {
    // 1080p takes level 4.0 (8) for its size.
    let settings = Settings {
        width: 1920,
        height: 1080,
        ..SETTINGS
    };
    for (least, claimed) in [(0, 8), (5, 8), (8, 8), (9, 9), (31, 31)] {
        let signal = Signal {
            least_level: least,
            ..Signal::default()
        };
        let encoder = Encoder::new(settings, &Limits::default()).unwrap();
        let said = header(&encoder.with_signal(signal).unwrap());
        assert_eq!(said.operating_points[0].seq_level_idx, claimed);
    }
}

#[test]
fn what_the_header_has_no_place_for_is_refused() {
    let none = Signal::default();
    for signal in [
        Signal {
            colour: Some([1, 13, 0]),
            ..none
        },
        Signal {
            chroma_position: 3,
            ..none
        },
        Signal {
            least_level: 32,
            ..none
        },
    ] {
        assert!(encoder().with_signal(signal).is_err(), "{signal:?}");
    }
}

#[test]
fn a_key_frame_comes_where_it_is_asked_for_and_the_interval_counts_from_it() {
    let shades: Vec<Vec<u16>> = (0..12u16).map(|n| vec![300 + 20 * n; 64 * 36]).collect();
    let chroma = vec![512; 32 * 18];
    let code = |asked: &[usize], threads: usize| {
        let mut gop = Gop::new(SETTINGS, 5, &Limits::default())
            .unwrap()
            .with_threads(Threads::new(threads))
            .with_signal(HDR)
            .unwrap();
        let mut reader = Stream::new();
        let (mut kinds, mut bytes) = (Vec::new(), Vec::new());
        for (n, y) in shades.iter().enumerate() {
            if asked.contains(&n) {
                gop.start_group();
            }
            let picture = Picture {
                y,
                u: &chroma,
                v: &chroma,
            };
            let coded = gop.encode(&picture).unwrap();
            let read = reader.temporal_unit(&coded.data, &Limits::default());
            kinds.push(read.unwrap()[0].header.frame_type == FrameType::Key);
            bytes.extend(coded.data);
        }
        let keys: Vec<usize> = (0..kinds.len()).filter(|&n| kinds[n]).collect();
        (keys, bytes)
    };
    assert_eq!(code(&[], 1).0, [0, 5, 10]);
    assert_eq!(code(&[0, 3, 4], 1).0, [0, 3, 4, 9]);
    assert_eq!(code(&[0, 3, 4], 1), code(&[0, 3, 4], 3));
}
