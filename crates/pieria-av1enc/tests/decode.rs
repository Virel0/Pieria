//! The encoder's reconstruction against a black-box decoder's output: `files/make.sh` ran
//! ffmpeg's libdav1d decoder on the streams the encoder made of pieria-quality's test pictures
//! and recorded checksums of each stream and of what the decoder made of it. The streams must
//! still be the same, and the reconstruction must be the decoded frames, bit for bit.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_av1enc::{Encoder, Picture, Settings};
use pieria_bits::crc32_ieee;
use pieria_core::Limits;

/// Encodes every frame of the raw `picture` and gives the stream and the reconstructions in
/// the raw format, as the decoder wrote them.
fn encode(picture: &[u8], settings: Settings) -> (Vec<u8>, Vec<u8>) {
    let encoder = Encoder::new(settings, &Limits::default()).unwrap();
    let (w, h) = (settings.width as usize, settings.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let wide = settings.bit_depth > 8;
    let bytes = (w * h + 2 * cw * ch) * if wide { 2 } else { 1 };
    let (mut stream, mut decoded) = (Vec::new(), Vec::new());
    for raw in picture.chunks_exact(bytes) {
        let samples: Vec<u16> = if wide {
            raw.as_chunks::<2>()
                .0
                .iter()
                .map(|&b| u16::from_le_bytes(b))
                .collect()
        } else {
            raw.iter().map(|&b| u16::from(b)).collect()
        };
        let (y, chroma) = samples.split_at(w * h);
        let (u, v) = chroma.split_at(cw * ch);
        let coded = encoder.encode(&Picture { y, u, v }).unwrap();
        stream.extend_from_slice(&coded.data);
        for plane in &coded.reconstruction {
            for &s in plane {
                if wide {
                    decoded.extend_from_slice(&s.to_le_bytes());
                } else {
                    decoded.push(s as u8);
                }
            }
        }
    }
    (stream, decoded)
}

#[test]
fn reconstructions_match_the_black_box_decoder() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let pictures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-quality/tests/files");
    let list = std::fs::read_to_string(here.join("decoded.txt")).unwrap();
    let mut checked = 0;
    for line in list.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let [
            name,
            width,
            height,
            bits,
            quantizer,
            stream_crc,
            decoded_crc,
        ] = f[..]
        else {
            panic!("bad line {line:?}");
        };
        let settings = Settings {
            width: width.parse().unwrap(),
            height: height.parse().unwrap(),
            bit_depth: bits.parse().unwrap(),
            quantizer: quantizer.parse().unwrap(),
        };
        let picture = std::fs::read(pictures.join(name)).unwrap();
        let (stream, decoded) = encode(&picture, settings);
        assert_eq!(
            format!("{:08x}", crc32_ieee(&stream)),
            stream_crc,
            "{name} at {quantizer}: the stream changed, so run tests/files/make.sh to check it \
             against the decoder again"
        );
        assert_eq!(
            format!("{:08x}", crc32_ieee(&decoded)),
            decoded_crc,
            "{name} at {quantizer}: the reconstruction differs from the decoder's output"
        );
        checked += 1;
    }
    assert_eq!(checked, 10);
}

#[test]
fn the_configuration_record_reads_back() {
    for bit_depth in [8, 10] {
        let settings = Settings {
            width: 64,
            height: 36,
            bit_depth,
            quantizer: 100,
        };
        let encoder = Encoder::new(settings, &Limits::default()).unwrap();
        let record = encoder.config_record();
        let config = pieria_headers::av1::parse_av1_config(&record).unwrap();
        let sequence = pieria_headers::av1::find_sequence_header(&config.config_obus)
            .unwrap()
            .unwrap();
        assert_eq!((config.profile, config.level, config.tier), (0, 31, 0));
        assert_eq!(config.high_bitdepth, bit_depth == 10);
        assert!(config.subsampling_x && config.subsampling_y && !config.monochrome);
        assert_eq!(config.initial_presentation_delay, None);
        assert_eq!(config.config_obus, encoder.sequence_header());
        assert_eq!(sequence.bit_depth, bit_depth);
        assert_eq!((sequence.width, sequence.height), (64, 36));
    }
}

#[test]
fn settings_out_of_range_are_refused() {
    let limits = Limits::default();
    let good = Settings {
        width: 64,
        height: 36,
        bit_depth: 8,
        quantizer: 100,
    };
    assert!(Encoder::new(good, &limits).is_ok());
    for bad in [
        Settings { width: 0, ..good },
        Settings { height: 0, ..good },
        Settings {
            bit_depth: 12,
            ..good
        },
        Settings {
            quantizer: 0,
            ..good
        },
        Settings {
            width: 4097,
            height: 16,
            ..good
        },
        Settings {
            width: 4096,
            height: 2305,
            ..good
        },
        Settings {
            width: 1,
            height: 65_537,
            ..good
        },
    ] {
        assert!(Encoder::new(bad, &limits).is_err(), "{bad:?}");
    }
    assert!(
        Encoder::new(
            Settings {
                width: 1,
                height: 65_536,
                ..good
            },
            &limits
        )
        .is_ok()
    );
    // A picture whose planes don't match the settings is refused, not encoded.
    let encoder = Encoder::new(good, &limits).unwrap();
    let y = vec![0u16; 64 * 36];
    let c = vec![0u16; 32 * 18];
    assert!(
        encoder
            .encode(&Picture {
                y: &y[1..],
                u: &c,
                v: &c
            })
            .is_err()
    );
    let over = vec![256u16; 32 * 18];
    assert!(
        encoder
            .encode(&Picture {
                y: &y,
                u: &over,
                v: &c
            })
            .is_err()
    );
}
