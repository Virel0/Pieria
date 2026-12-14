//! Sequences of key and inter frames against a black-box decoder: `files/make.sh` ran dav1d
//! on the streams the encoder made of pieria-quality's test pictures and of moving patterns,
//! and recorded checksums of each stream and of the frames decoded. The streams must still be
//! the same, and the reconstructions must be the decoded frames, bit for bit.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_av1enc::{Gop, Picture, Rate, Settings, Tools};
use pieria_bits::crc32_ieee;
use pieria_core::Limits;
use pieria_headers::av1::{FrameType, Stream};

/// The stream and the reconstructions, as raw video, of every frame of `raw`.
fn encode(raw: &[u8], settings: Settings, key_interval: u32) -> (Vec<u8>, Vec<u8>) {
    encode_with(raw, settings, key_interval, Tools::NONE)
}

/// [`encode`] with the in-loop filters of `tools`.
fn encode_with(
    raw: &[u8],
    settings: Settings,
    key_interval: u32,
    tools: Tools,
) -> (Vec<u8>, Vec<u8>) {
    encode_rated(raw, settings, key_interval, tools, Rate::ConstantQuality)
}

/// [`encode_with`] at quantizers `rate` picks.
fn encode_rated(
    raw: &[u8],
    settings: Settings,
    key_interval: u32,
    tools: Tools,
    rate: Rate,
) -> (Vec<u8>, Vec<u8>) {
    let mut gop = Gop::new(settings, key_interval, &Limits::default())
        .unwrap()
        .with_tools(tools)
        .with_rate(rate)
        .unwrap();
    let (w, h) = (settings.width as usize, settings.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let wide = settings.bit_depth > 8;
    let bytes = (w * h + 2 * cw * ch) * if wide { 2 } else { 1 };
    let (mut stream, mut decoded) = (Vec::new(), Vec::new());
    for frame in raw.chunks_exact(bytes) {
        let samples: Vec<u16> = if wide {
            let pairs = frame.as_chunks::<2>().0;
            pairs.iter().map(|&b| u16::from_le_bytes(b)).collect()
        } else {
            frame.iter().map(|&b| u16::from(b)).collect()
        };
        let (y, chroma) = samples.split_at(w * h);
        let (u, v) = chroma.split_at(cw * ch);
        let coded = gop.encode(&Picture { y, u, v }).unwrap();
        stream.extend_from_slice(&coded.data);
        for &s in coded.reconstruction.iter().flatten() {
            if wide {
                decoded.extend_from_slice(&s.to_le_bytes());
            } else {
                decoded.push(s as u8);
            }
        }
    }
    (stream, decoded)
}

/// `T( t, P, A )` of `files/make.sh`: a triangle wave of period `p` from 0 to `a`.
fn tri(t: i64, p: i64, a: i64) -> i64 {
    (2 * t.rem_euclid(p) - p).abs() * a / p
}

/// The moving pictures `files/make.sh` makes for `pan`, `zoom` and `noise`, as raw
/// `yuv420p` or `yuv420p10le` bytes: see `moving` there.
fn moving(kind: &str, settings: Settings, frames: i64) -> Vec<u8> {
    let (w, h) = (i64::from(settings.width), i64::from(settings.height));
    let wide = settings.bit_depth > 8;
    let mut out = Vec::new();
    for f in 0..frames {
        let planes = [
            (w, h, 1),
            ((w + 1) / 2, (h + 1) / 2, 2),
            ((w + 1) / 2, (h + 1) / 2, 2),
        ];
        for (p, (pw, ph, s)) in (0i64..).zip(planes) {
            for y in 0..ph {
                for x in 0..pw {
                    let v = if kind == "noise" {
                        let n = (2_654_435_761 * x
                            + 2_246_822_519 * y
                            + 3_266_489_917 * p
                            + 668_265_263 * f)
                            & 0xFFFF_FFFF;
                        (n ^ (n >> 15)) & ((1 << settings.bit_depth) - 1)
                    } else {
                        let (mut gx, mut gy) = (16 * s * x, 16 * s * y);
                        if kind == "pan" {
                            (gx, gy) = (gx + 38 * f, gy - 26 * f);
                        } else {
                            gx = (64 * gx + 8 * w * f).div_euclid(64 + f);
                            gy = (64 * gy + 8 * h * f).div_euclid(64 + f);
                        }
                        let v = 20
                            + tri(gx, 640, 90)
                            + tri(gy + gx.div_euclid(3), 448, 70)
                            + tri(gx - 2 * gy + 448 * p, 1024, 60);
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
    }
    out
}

#[test]
fn sequences_match_the_black_box_decoder() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let pictures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-quality/tests/files");
    let list = std::fs::read_to_string(here.join("sequences.txt")).unwrap();
    let mut checked = 0;
    for line in list.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let [
            name,
            width,
            height,
            bits,
            quantizer,
            interval,
            frames,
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
        let raw = if ["pan", "zoom", "noise"].contains(&name) {
            moving(name, settings, frames.parse().unwrap())
        } else {
            std::fs::read(pictures.join(name)).unwrap()
        };
        let (stream, decoded) = encode(&raw, settings, interval.parse().unwrap());
        assert_eq!(
            format!("{:08x}", crc32_ieee(&stream)),
            stream_crc,
            "{line}: the stream changed, so run tests/files/make.sh to check it against the \
             decoder again"
        );
        assert_eq!(
            format!("{:08x}", crc32_ieee(&decoded)),
            decoded_crc,
            "{line}: the reconstruction differs from the decoder's output"
        );
        checked += 1;
    }
    assert_eq!(checked, 12);
}

/// The tools a name of `files/filtered.txt` stands for, as the `av1_encode` example reads it;
/// none for a name it doesn't know.
fn tools(names: &str) -> Option<Tools> {
    let mut tools = Tools::NONE;
    for name in names.split(',') {
        match name {
            "all" => tools = Tools::ALL,
            "none" => {}
            "deblock" => tools.deblock = true,
            "cdef" => tools.cdef = true,
            "restoration" => tools.restoration = true,
            _ => return None,
        }
    }
    Some(tools)
}

#[test]
fn filtered_sequences_match_the_black_box_decoder() {
    // The sequences of sequences.txt again, with in-loop filters, and a few sized to target
    // bit rates: files/make.sh ran dav1d on the streams and recorded them in filtered.txt.
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let pictures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-quality/tests/files");
    let list = std::fs::read_to_string(here.join("filtered.txt")).unwrap();
    let mut checked = 0;
    for line in list.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let [
            names,
            name,
            width,
            height,
            bits,
            quantizer,
            interval,
            frames,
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
        let raw = if ["pan", "zoom", "noise"].contains(&name) {
            moving(name, settings, frames.parse().unwrap())
        } else {
            std::fs::read(pictures.join(name)).unwrap()
        };
        // TOOLS@BITS: a target of BITS a second at 25 frames a second.
        let (names, rate) = match names.split_once('@') {
            Some((names, bits)) => (
                names,
                Rate::TargetBitrate {
                    bits_per_second: bits.parse().unwrap(),
                    frame_rate: (25, 1),
                },
            ),
            None => (names, Rate::ConstantQuality),
        };
        let interval = interval.parse().unwrap();
        let (stream, decoded) = encode_rated(&raw, settings, interval, tools(names).unwrap(), rate);
        assert_eq!(
            format!("{:08x}", crc32_ieee(&stream)),
            stream_crc,
            "{line}: the stream changed, so run tests/files/make.sh to check it against the \
             decoder again"
        );
        assert_eq!(
            format!("{:08x}", crc32_ieee(&decoded)),
            decoded_crc,
            "{line}: the reconstruction differs from the decoder's output"
        );
        checked += 1;
    }
    assert_eq!(checked, 5 * 12 + 3 * 3);
}

#[test]
fn the_deblocking_filter_makes_moving_pictures_nearer_their_source() {
    // At a coarse quantizer, the filtered reconstruction of a pan is nearer the source than
    // the unfiltered one, and the inter frames' headers carry the levels.
    let settings = Settings {
        width: 128,
        height: 96,
        bit_depth: 8,
        quantizer: 200,
    };
    let raw = moving("pan", settings, 3);
    let error = |decoded: &[u8]| -> u64 {
        let luma = 128 * 96;
        raw.chunks_exact(luma * 3 / 2)
            .zip(decoded.chunks_exact(luma * 3 / 2))
            .map(|(a, b)| {
                a[..luma]
                    .iter()
                    .zip(&b[..luma])
                    .map(|(&x, &y)| (i64::from(x) - i64::from(y)).pow(2) as u64)
                    .sum::<u64>()
            })
            .sum()
    };
    let (_, plain) = encode(&raw, settings, 10);
    let (_, filtered) = encode_with(&raw, settings, 10, tools("deblock").unwrap());
    assert!(error(&filtered) < error(&plain));
    let mut gop = Gop::new(settings, 10, &Limits::default())
        .unwrap()
        .with_tools(tools("deblock").unwrap());
    let mut reader = Stream::new();
    for frame in raw.as_chunks::<{ 128 * 96 * 3 / 2 }>().0 {
        let samples: Vec<u16> = frame.iter().map(|&b| u16::from(b)).collect();
        let (y, chroma) = samples.split_at(128 * 96);
        let (u, v) = chroma.split_at(64 * 48);
        let coded = gop.encode(&Picture { y, u, v }).unwrap();
        let frames = reader
            .temporal_unit(&coded.data, &Limits::default())
            .unwrap();
        let levels = frames[0].header.loop_filter.loop_filter_level;
        assert!(levels[0] > 0 && levels[1] > 0, "{levels:?}");
    }
}

#[test]
fn cdef_never_takes_key_frames_further_from_their_source() {
    // CDEF's strengths are chosen so that no frame ends further from its source, all three
    // planes together, than the deblocked frame CDEF starts from; key frames alone, so that
    // each starts from the same deblocked frame with CDEF or without.
    for (bit_depth, quantizer) in [(8, 160), (10, 90)] {
        let settings = Settings {
            width: 96,
            height: 80,
            bit_depth,
            quantizer,
        };
        let raw = moving("zoom", settings, 2);
        let error = |decoded: &[u8]| -> u64 {
            let wide = bit_depth > 8;
            let read = |b: &[u8]| -> Vec<i64> {
                if wide {
                    b.as_chunks::<2>()
                        .0
                        .iter()
                        .map(|&p| i64::from(u16::from_le_bytes(p)))
                        .collect()
                } else {
                    b.iter().map(|&s| i64::from(s)).collect()
                }
            };
            read(&raw)
                .iter()
                .zip(read(decoded))
                .map(|(a, b)| (a - b).pow(2) as u64)
                .sum()
        };
        let (_, deblocked) = encode_with(&raw, settings, 1, tools("deblock").unwrap());
        let (_, filtered) = encode_with(&raw, settings, 1, tools("deblock,cdef").unwrap());
        assert!(error(&filtered) <= error(&deblocked));
    }
}

#[test]
fn loop_restoration_never_takes_key_frames_further_from_their_source() {
    // Each plane's restoration is chosen so that it ends no further from its source than
    // CDEF's output; key frames alone, so that each starts from the same frame either way.
    for (bit_depth, quantizer) in [(8, 160), (10, 90)] {
        let settings = Settings {
            width: 96,
            height: 80,
            bit_depth,
            quantizer,
        };
        let raw = moving("pan", settings, 2);
        let error = |decoded: &[u8]| -> u64 {
            let read = |b: &[u8]| -> Vec<i64> {
                if bit_depth > 8 {
                    b.as_chunks::<2>()
                        .0
                        .iter()
                        .map(|&p| i64::from(u16::from_le_bytes(p)))
                        .collect()
                } else {
                    b.iter().map(|&s| i64::from(s)).collect()
                }
            };
            read(&raw)
                .iter()
                .zip(read(decoded))
                .map(|(a, b)| (a - b).pow(2) as u64)
                .sum()
        };
        let (_, before) = encode_with(&raw, settings, 1, tools("deblock,cdef").unwrap());
        let (_, after) = encode_with(&raw, settings, 1, Tools::ALL);
        assert!(error(&after) <= error(&before));
    }
}

#[test]
fn frames_with_cdef_code_its_strengths() {
    // A zoom at a coarse quantizer: every frame filters with some strength, and the header
    // says so.
    let settings = Settings {
        width: 128,
        height: 96,
        bit_depth: 8,
        quantizer: 160,
    };
    let raw = moving("zoom", settings, 3);
    let mut gop = Gop::new(settings, 10, &Limits::default())
        .unwrap()
        .with_tools(tools("cdef").unwrap());
    let mut reader = Stream::new();
    for frame in raw.as_chunks::<{ 128 * 96 * 3 / 2 }>().0 {
        let samples: Vec<u16> = frame.iter().map(|&b| u16::from(b)).collect();
        let (y, chroma) = samples.split_at(128 * 96);
        let (u, v) = chroma.split_at(64 * 48);
        let coded = gop.encode(&Picture { y, u, v }).unwrap();
        let frames = reader
            .temporal_unit(&coded.data, &Limits::default())
            .unwrap();
        let cdef = &frames[0].header.cdef;
        let sets = 1 << cdef.cdef_bits;
        let strengths = cdef.cdef_y_pri_strength[..sets]
            .iter()
            .chain(&cdef.cdef_y_sec_strength[..sets])
            .chain(&cdef.cdef_uv_pri_strength[..sets])
            .chain(&cdef.cdef_uv_sec_strength[..sets]);
        assert!(strengths.copied().any(|s| s > 0), "{cdef:?}");
    }
}

/// Codes the 8-bit `raw` with `gop`: the bytes of each frame, its quantizer, and the squared
/// luma error of all of them.
fn sized(gop: &mut Gop, raw: &[u8], settings: Settings) -> (Vec<usize>, Vec<u8>, u64) {
    let luma = (settings.width * settings.height) as usize;
    let chroma = (settings.width.div_ceil(2) * settings.height.div_ceil(2)) as usize;
    let (mut bytes, mut quantizers, mut error) = (Vec::new(), Vec::new(), 0u64);
    for frame in raw.chunks_exact(luma + 2 * chroma) {
        let samples: Vec<u16> = frame.iter().map(|&b| u16::from(b)).collect();
        let (y, rest) = samples.split_at(luma);
        let (u, v) = rest.split_at(chroma);
        let coded = gop.encode(&Picture { y, u, v }).unwrap();
        error += y
            .iter()
            .zip(&coded.reconstruction[0])
            .map(|(&a, &b)| (i64::from(a) - i64::from(b)).pow(2) as u64)
            .sum::<u64>();
        bytes.push(coded.data.len());
        quantizers.push(coded.quantizer);
    }
    (bytes, quantizers, error)
}

#[test]
fn a_target_bit_rate_is_met_over_a_sequence() {
    // 40 frames of a pan at 25 frames a second, a key frame every 20, from a quantizer far
    // from the target's: the stream comes within 5% of the target, with every filter and
    // without, and a higher target buys a nearer reconstruction.
    let settings = Settings {
        width: 128,
        height: 96,
        bit_depth: 8,
        quantizer: 220,
    };
    let raw = moving("pan", settings, 40);
    for tools in [Tools::NONE, Tools::ALL] {
        let mut errors = Vec::new();
        for bits_per_second in [60_000, 240_000] {
            let rate = Rate::TargetBitrate {
                bits_per_second,
                frame_rate: (25, 1),
            };
            let mut gop = Gop::new(settings, 20, &Limits::default())
                .unwrap()
                .with_tools(tools)
                .with_rate(rate)
                .unwrap();
            let (bytes, quantizers, error) = sized(&mut gop, &raw, settings);
            let total = bytes.iter().sum::<usize>() as f64 * 8.0;
            let wanted = bits_per_second as f64 * 40.0 / 25.0;
            assert!((total / wanted - 1.0).abs() < 0.05, "{total} vs {wanted}");
            assert!(
                quantizers.iter().any(|&q| q != quantizers[0]),
                "{quantizers:?}"
            );
            errors.push(error);
        }
        assert!(errors[1] < errors[0], "{errors:?}");
    }
}

#[test]
fn constant_quality_codes_every_frame_at_the_quantizer() {
    let (settings, raw) = pan(6);
    let mut gop = Gop::new(settings, 3, &Limits::default())
        .unwrap()
        .with_rate(Rate::ConstantQuality)
        .unwrap();
    let (_, quantizers, _) = sized(&mut gop, &raw, settings);
    assert_eq!(quantizers, [settings.quantizer; 6]);
    let empty = Rate::TargetBitrate {
        bits_per_second: 0,
        frame_rate: (25, 1),
    };
    let gop = Gop::new(settings, 3, &Limits::default()).unwrap();
    assert!(gop.with_rate(empty).is_err());
}

fn pan(frames: i64) -> (Settings, Vec<u8>) {
    let settings = Settings {
        width: 64,
        height: 48,
        bit_depth: 8,
        quantizer: 100,
    };
    (settings, moving("pan", settings, frames))
}

#[test]
fn key_frames_come_at_the_interval_and_inter_frames_between() {
    let (settings, raw) = pan(7);
    let mut gop = Gop::new(settings, 3, &Limits::default()).unwrap();
    let mut reader = Stream::new();
    let mut kinds = Vec::new();
    let luma = 64 * 48;
    for frame in raw.chunks_exact(luma * 3 / 2) {
        let samples: Vec<u16> = frame.iter().map(|&b| u16::from(b)).collect();
        let (y, chroma) = samples.split_at(luma);
        let (u, v) = chroma.split_at(luma / 4);
        let coded = gop.encode(&Picture { y, u, v }).unwrap();
        let frames = reader
            .temporal_unit(&coded.data, &Limits::default())
            .unwrap();
        assert_eq!(frames.len(), 1);
        let h = &frames[0].header;
        assert!(h.show_frame);
        if h.frame_type == FrameType::Inter {
            // From slot 0 alone, which it refreshes; default CDFs; quarter samples; the
            // regular filter; no motion modes, compound references or loop filter.
            assert_eq!((h.ref_frame_idx, h.refresh_frame_flags), ([0; 7], 1));
            assert_eq!(h.primary_ref_frame, 7);
            assert!(!h.allow_high_precision_mv && !h.is_filter_switchable);
            assert_eq!(h.interpolation_filter, 0);
            assert!(!h.is_motion_mode_switchable && !h.reference_select && !h.error_resilient_mode);
            assert_eq!(h.loop_filter.loop_filter_level, [0; 4]);
        }
        kinds.push(h.frame_type);
    }
    use FrameType::{Inter, Key};
    assert_eq!(kinds, [Key, Inter, Inter, Key, Inter, Inter, Key]);
}

#[test]
fn inter_frames_copy_a_still_picture() {
    // The same picture four times: each inter frame keeps the key frame's reconstruction, for
    // a few bytes of headers and skipped 64 × 64 blocks.
    let (settings, raw) = pan(1);
    let still: Vec<u8> = raw.repeat(4);
    let (stream, decoded) = encode(&still, settings, 10);
    let (key, first) = encode(&raw, settings, 10);
    assert_eq!(decoded, first.repeat(4));
    let inter = stream.len() - key.len();
    assert!(inter < 3 * 40, "{inter} bytes for three inter frames");
}

#[test]
fn inter_frames_take_fewer_bits_on_motion() {
    // Past the first frame, which both code alike, inter frames take under half the bytes
    // key frames take for the same moving pictures, headers included.
    let (settings, raw) = pan(4);
    let (first, _) = encode(&raw[..64 * 48 * 3 / 2], settings, 1);
    let (keys, _) = encode(&raw, settings, 1);
    let (inter, _) = encode(&raw, settings, 10);
    let (keys, inter) = (keys.len() - first.len(), inter.len() - first.len());
    assert!(inter * 2 < keys, "{inter} vs {keys}");
}

#[test]
fn a_key_frame_interval_of_zero_is_refused() {
    let (settings, _) = pan(1);
    assert!(Gop::new(settings, 0, &Limits::default()).is_err());
    assert!(Gop::new(settings, 1, &Limits::default()).is_ok());
}
