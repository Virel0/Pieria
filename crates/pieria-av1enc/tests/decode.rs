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

use pieria_av1enc::{Encoder, Picture, Settings, ivf_frame_header, ivf_header};
use pieria_bits::crc32_ieee;
use pieria_core::Limits;

/// Encodes every frame of the raw `picture` and gives the stream and the reconstructions in
/// the raw format, as the decoder wrote them.
fn encode(picture: &[u8], settings: Settings) -> (Vec<u8>, Vec<u8>) {
    let encoder = Encoder::new(settings, &Limits::default()).unwrap();
    let encoder = encoder.with_reconstruction();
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

/// The pictures `files/make.sh` makes for the names `synthetic` and `noise`, as raw
/// `yuv420p` or `yuv420p10le` bytes. Per plane `p`, sample `(x, y)` is, for `synthetic`,
/// `(3x² + 5y² + 7xy + 91p + (13x xor 29y)) mod 251`, times 4 plus `(x + y) mod 4` at 10 bits;
/// for `noise`, `h = (2654435761x + 2246822519y + 3266489917p) mod 2³²`, then `h xor (h >> 15)`
/// masked to the bit depth.
fn synthetic(kind: &str, settings: Settings) -> Vec<u8> {
    let (w, h) = (u64::from(settings.width), u64::from(settings.height));
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let wide = settings.bit_depth > 8;
    let mut out = Vec::new();
    for (p, (pw, ph)) in [(w, h), (cw, ch), (cw, ch)].into_iter().enumerate() {
        let p = p as u64;
        for y in 0..ph {
            for x in 0..pw {
                let v = if kind == "noise" {
                    let n =
                        (2_654_435_761 * x + 2_246_822_519 * y + 3_266_489_917 * p) & 0xFFFF_FFFF;
                    (n ^ (n >> 15)) & ((1 << settings.bit_depth) - 1)
                } else {
                    let v =
                        (3 * x * x + 5 * y * y + 7 * x * y + 91 * p + ((13 * x) ^ (29 * y))) % 251;
                    if wide { v * 4 + (x + y) % 4 } else { v }
                };
                if wide {
                    out.extend_from_slice(&(v as u16).to_le_bytes());
                } else {
                    out.push(v as u8);
                }
            }
        }
    }
    out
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
        let picture = if name == "synthetic" || name == "noise" {
            synthetic(name, settings)
        } else {
            std::fs::read(pictures.join(name)).unwrap()
        };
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
    assert_eq!(checked, 16);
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
        assert_eq!((config.profile, config.level, config.tier), (0, 0, 0));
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

#[test]
fn ivf_headers_hold_sizes_up_to_16_bits() {
    let header = ivf_header(65_535, 1, 25, 1, 3).unwrap();
    assert_eq!(&header[..12], b"DKIF\0\0\x20\0AV01");
    assert_eq!(&header[12..16], &[0xff, 0xff, 1, 0]);
    assert_eq!(&header[16..28], &[25, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0]);
    assert_eq!(ivf_header(1, 65_536, 25, 1, 1), None);
    assert_eq!(ivf_header(65_536, 1, 25, 1, 1), None);
    assert_eq!(
        ivf_frame_header(258, 1),
        [2, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]
    );
}

#[test]
fn the_largest_allocation_is_checked_against_one_allocation_s_limit() {
    let settings = Settings {
        width: 3840,
        height: 2160,
        bit_depth: 10,
        quantizer: 100,
    };
    assert!(Encoder::new(settings, &Limits::default()).is_ok());
    // The temporal unit: the frame's bound, 128 + 1.25 · (3840 · 2160 · 15 / 8), and 64 bytes
    // for the other OBUs; more than a luma plane of 3840 x 2176 at 2 bytes.
    let unit = 128 + 3840 * 2160 * 15 / 8 * 5 / 4 + 64;
    let limits = |max_allocation| Limits {
        max_allocation,
        ..Limits::default()
    };
    assert!(Encoder::new(settings, &limits(unit)).is_ok());
    assert!(Encoder::new(settings, &limits(unit - 1)).is_err());
}

#[test]
fn a_frame_past_its_level_s_compression_ratio_is_coded_coarser() {
    // Full-scale 10-bit noise at the finest quantizer takes nearly 3 bytes a luma sample;
    // Annex A allows a 64 x 48 frame (level 2.0) 7328 bytes of OBU.
    let settings = Settings {
        width: 64,
        height: 48,
        bit_depth: 10,
        quantizer: 1,
    };
    let encoder = Encoder::new(settings, &Limits::default()).unwrap();
    let picture = synthetic("noise", settings);
    let (stream, _) = encode(&picture, settings);
    let frame_obu = stream.len() - 2 - encoder.sequence_header().len();
    assert!(frame_obu <= 7328, "{frame_obu} bytes");
    let frames = pieria_headers::av1::Stream::new()
        .temporal_unit(&stream, &Limits::default())
        .unwrap();
    assert!(frames[0].header.quantization.base_q_idx > 1);
}

#[test]
fn the_configuration_record_claims_the_sequence_header_s_level() {
    for (width, height, level) in [(64, 36, 0), (1920, 1080, 8), (4096, 2304, 16), (64, 15, 31)] {
        let settings = Settings {
            width,
            height,
            bit_depth: 8,
            quantizer: 100,
        };
        let encoder = Encoder::new(settings, &Limits::default()).unwrap();
        let config = pieria_headers::av1::parse_av1_config(&encoder.config_record()).unwrap();
        let sequence = pieria_headers::av1::find_sequence_header(&config.config_obus)
            .unwrap()
            .unwrap();
        assert_eq!(
            (config.level, sequence.level),
            (level, level),
            "{width} x {height}"
        );
        assert_eq!((config.tier, sequence.tier), (0, 0));
    }
}
