//! Reads any bytes as a Dolby Vision RPU, both as they are and with their CRC made to match (so
//! the reader goes past its check), with and without earlier sequence information; rewrites
//! each as a NAL unit for profile 8.1. Nothing panics or allocates more than the data could
//! hold, an RPU that reads writes back to bytes that read as the same RPU, and a rewritten RPU
//! reads, with its residual off. Each RPU that reads also goes through profile 5's composer and
//! conversion on a small picture made of the same bytes: whatever it refuses, nothing panics,
//! and what it makes are 10-bit codes of the picture's size. The quick composer gives the same luma,
//! and what the processor makes of its picture, tone-mapped or as HDR10, is whole.
//!
//! Bytes that start with [`STRUCTURED`] instead fill an RPU that is valid by construction (any
//! depths, denominator, pivots, piece kinds, orders and coefficients within CCM's ranges, any
//! matrices and offsets), so every such input reaches the composer and the conversion, which
//! must take it.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::{Limits, Threads};
use pieria_dolby_vision::{
    Composer, Conversion, Mastering, Picture, Quick, Rpus, Step, compose, to_hdr10,
};
use pieria_headers::dolby_vision::rpu::{Coef, Dm, Frame, Piece, Prediction, Rpu, Sequence, To81};
use pieria_headers::nal;

fn earlier() -> Sequence {
    Sequence {
        chroma_resampling_explicit_filter: false,
        coefficient_data_type: 0,
        coefficient_log2_denom: 23,
        vdr_rpu_normalized_idc: 1,
        bl_video_full_range: false,
        bl_bit_depth_minus8: 2,
        el_bit_depth_minus8: 2,
        vdr_bit_depth_minus8: 4,
        spatial_resampling_filter: false,
        reserved_zero_3bits: 0,
        el_spatial_resampling_filter: true,
        disable_residual: false,
    }
}

/// `rpu` through profile 5's composer and conversion, on a 5 x 3 picture of `data`'s bytes.
fn profile_5(rpu: &Rpu, data: &[u8]) {
    let Ok(step) = Rpus::new().take(rpu) else {
        return;
    };
    let mut bytes = data.iter().cycle().copied();
    let mut plane = |n: usize| -> Vec<u16> {
        (0..n)
            .map(|_| u16::from_le_bytes([bytes.next().unwrap_or(0), bytes.next().unwrap_or(0)]))
            .collect()
    };
    let bl = Picture {
        size: [5, 3],
        planes: [plane(15), plane(6), plane(6)],
    };
    run(&step, &bl);
}

/// `bl` composed and converted as `step` says: in range, and of `bl`'s size.
fn run(step: &Step, bl: &Picture) {
    let limits = Limits::default();
    let ipt = compose(&step.composer, bl, &limits).unwrap();
    let top = (1u16 << step.composer.hdr_bit_depth()) - 1;
    assert!(ipt.planes.iter().flatten().all(|&v| v <= top));
    let hdr = to_hdr10(&step.conversion, &ipt, &limits).unwrap();
    assert_eq!(hdr.planes.each_ref().map(Vec::len), bl.planes.each_ref().map(Vec::len));
    assert!(hdr.planes.iter().flatten().all(|&v| v <= 1023));
    assert!(step.mastering.peak.is_finite() && step.mastering.black.is_finite());
    quick(step, bl);
}

/// `bl`, as a decoder would give it, through the quick composer and the processor's tone mapping.
fn quick(step: &Step, bl: &Picture) {
    let limits = Limits::default();
    let quick = Quick::new(&step.composer);
    let [given, depth] = quick.depths();
    let mut bl = bl.clone();
    bl.planes.iter_mut().flatten().for_each(|s| *s >>= 16 - given);
    let packed = |picture: &Picture, depth: u8| -> Vec<u8> {
        let [y, cb, cr] = &picture.planes;
        let samples = y.iter().chain(cb.iter().zip(cr).flat_map(|(b, r)| [b, r]));
        samples.flat_map(|s| (s << (16 - depth)).to_le_bytes()).collect()
    };
    let (mut one, mut shared) = (Vec::new(), Vec::new());
    for (threads, out) in [(1, &mut one), (3, &mut shared)] {
        let threads = Threads::new(threads);
        quick.picture(&packed(&bl, given), bl.size, threads, out).unwrap();
    }
    assert_eq!(one, shared);
    let exact = packed(&compose(&step.composer, &bl, &limits).unwrap(), depth);
    let luma = 2 * bl.planes[0].len();
    assert_eq!((one.len(), &one[..luma]), (exact.len(), &exact[..luma]));

    let parts = step.conversion.parts();
    let toned = pieria_scale::Colour::ToneMap {
        transfer: pieria_scale::Transfer::Pq,
        range: [0.0, 1000.0],
        target: 203.0,
    };
    let settings = |colour| pieria_scale::Settings {
        input: bl.size,
        output: [4, 4],
        depth,
        full_range: false,
        siting: [[0.0, 0.5]; 2],
        filter: pieria_scale::Filter::Bicubic,
        colour,
    };
    for (colour, bytes) in [(toned, 24), (pieria_scale::Colour::Hdr10, 48)] {
        let made = converted(&settings(colour), (&parts, &one));
        assert!(made.iter().all(|m| m.len() == bytes && *m == made[0]));
        if bytes == 48 {
            let low = made[0].chunks(2).map(|s| u16::from_le_bytes([s[0], s[1]]) & 63);
            assert!(low.into_iter().all(|bits| bits == 0));
        }
    }
}

/// `picture`, composed, by each twin of the scaler `settings` describe, its colours as `parts` say.
fn converted(
    settings: &pieria_scale::Settings,
    (parts, picture): (&pieria_dolby_vision::ConversionParts, &[u8]),
) -> Vec<Vec<u8>> {
    let limits = Limits::default();
    let mut made = Vec::new();
    for mut scaler in pieria_scale::twins::scalers(settings, &limits).unwrap() {
        let coding = pieria_scale::Coding {
            zeros: parts.offset.map(|o| o * parts.scale),
            signals: parts.ycc,
            light: parts.lms_to_rgb,
        };
        scaler.code(&coding).unwrap();
        let mut out = Vec::new();
        scaler.picture(picture, &mut out).unwrap();
        made.push(out);
    }
    made
}

/// The first byte of an input for the structured mode.
const STRUCTURED: u8 = 0xD5;

/// The input a byte at a time, then zeros.
struct Bytes<'a>(std::slice::Iter<'a, u8>);

impl Bytes<'_> {
    fn u8(&mut self) -> u8 {
        self.0.next().copied().unwrap_or(0)
    }

    fn u16(&mut self) -> u16 {
        u16::from_le_bytes([self.u8(), self.u8()])
    }

    fn u32(&mut self) -> u32 {
        u32::from_le_bytes([self.u8(), self.u8(), self.u8(), self.u8()])
    }

    /// A coefficient whose integer part is from `low` for `span` values, with `denom`
    /// fractional bits.
    fn coef(&mut self, low: i64, span: i64, denom: u8) -> Coef {
        Coef {
            int: low + i64::from(self.u32()).rem_euclid(span),
            frac: u64::from(self.u32()) & ((1u64 << denom) - 1),
        }
    }

    /// A mapping piece: a polynomial, or (`mmr`) a regression.
    fn piece(&mut self, mmr: bool, denom: u8) -> Piece {
        if mmr {
            let order_minus1 = self.u8() % 3;
            Piece::Mmr {
                order_minus1,
                constant: self.coef(-65_536, 131_072, denom),
                coefs: (0..=order_minus1)
                    .map(|_| std::array::from_fn(|_| self.coef(-65_536, 131_072, denom)))
                    .collect(),
            }
        } else {
            let order_minus1 = self.u8() % 2;
            Piece::Polynomial {
                order_minus1,
                coefs: (0..order_minus1 + 2).map(|_| self.coef(-64, 128, denom)).collect(),
            }
        }
    }

    /// `pred_pivot_value`s whose sums stay within `top`, and a piece between each two.
    fn mapping(&mut self, cmp: usize, top: u32, denom: u8) -> (Vec<u16>, Vec<Piece>) {
        let count = self.u8() % 16 + 2;
        let mut left = top;
        let mut pivots = Vec::new();
        for _ in 0..count {
            let p = u32::from(self.u16()) % (left + 1);
            left -= p;
            pivots.push(p as u16);
        }
        let pieces = (1..count)
            .map(|_| {
                let mmr = cmp > 0 && self.u8() & 1 == 1;
                self.piece(mmr, denom)
            })
            .collect();
        (pivots, pieces)
    }
}

/// The structured mode: an RPU's sequence, mapping and display management data made from the
/// bytes, always valid, through the composer and the conversion on a picture of up to 8 x 8.
fn structured(data: &[u8]) {
    let mut b = Bytes(data.iter());
    let flags = b.u8();
    let bl = if flags & 1 == 0 { 2 } else { 0 };
    let hdr = if flags & 2 == 0 { 4 } else { 2 };
    let denom = b.u8() % 33;
    let mut sequence = earlier();
    sequence.coefficient_log2_denom = denom;
    sequence.bl_bit_depth_minus8 = bl;
    sequence.vdr_bit_depth_minus8 = hdr;
    sequence.disable_residual = flags & 4 == 0;
    let top = (1u32 << (bl + 8)) - 1;
    let [m0, m1, m2] = [0, 1, 2].map(|cmp| b.mapping(cmp, top, denom));
    let frame = Frame {
        vdr_rpu_id: 0,
        mapping_color_space: 0,
        mapping_chroma_format_idc: 0,
        pivots: [m0.0, m1.0, m2.0],
        nlq_header: None,
        pieces: [m0.1, m1.1, m2.1],
        nlq: None,
    };
    let composer = Composer::new(&sequence, &frame).unwrap();
    let dm = Dm {
        affected_dm_metadata_id: 0,
        current_dm_metadata_id: 0,
        scene_refresh_flag: 0,
        ycc_to_rgb: std::array::from_fn(|_| b.u16() as i16),
        ycc_to_rgb_offset: std::array::from_fn(|_| b.u32()),
        rgb_to_lms: std::array::from_fn(|_| b.u16() as i16),
        signal_eotf: 65_535,
        signal_eotf_params: [0, 0],
        signal_eotf_param2: 0,
        signal_bit_depth: 12,
        signal_color_space: 2,
        signal_chroma_format: 0,
        signal_full_range_flag: 1,
        source_min_pq: b.u16(),
        source_max_pq: b.u16(),
        source_diagonal: 0,
        ext_blocks: Vec::new(),
    };
    let conversion = Conversion::new(&dm, composer.hdr_bit_depth()).unwrap();
    let step = Step {
        composer,
        conversion,
        mastering: Mastering::of(&dm),
    };
    let size = [u32::from(b.u8() % 8 + 1), u32::from(b.u8() % 8 + 1)];
    let [cw, ch] = size.map(|s| s.div_ceil(2) as usize);
    let mut plane = |n: usize| (0..n).map(|_| b.u16()).collect::<Vec<_>>();
    let luma = plane(size[0] as usize * size[1] as usize);
    let planes = [luma, plane(cw * ch), plane(cw * ch)];
    run(&step, &Picture { size, planes });
}

fuzz_target!(|data: &[u8]| {
    if let Some((&STRUCTURED, rest)) = data.split_first() {
        structured(rest);
        return;
    }
    let mut fixed = vec![0x19];
    fixed.extend_from_slice(data);
    fixed.extend_from_slice(&pieria_bits::crc32_mpeg2(data).to_be_bytes());
    fixed.push(0x80);
    let seq = earlier();
    for rbsp in [data, &fixed[..]] {
        for before in [None, Some(&seq)] {
            let Ok(rpu) = Rpu::parse(rbsp, before) else {
                continue;
            };
            let mut with_sequence = rpu.clone();
            with_sequence.sequence = rpu.sequence.or(before.copied());
            profile_5(&with_sequence, data);
            let written = rpu.write(before).unwrap();
            assert_eq!(Rpu::parse(&written, before).unwrap(), rpu);
        }
        let mut unit = vec![0x7C, 0x01];
        unit.extend_from_slice(&nal::emulation_prevented(rbsp));
        let mut to81 = To81::new();
        if let Ok(out) = to81.nal(&unit) {
            let read = Rpu::parse(&nal::rbsp(&out[2..]), None).unwrap();
            let seq = read.sequence.unwrap();
            assert!(seq.disable_residual && !seq.el_spatial_resampling_filter);
            if let Prediction::Sent(frame) = &read.prediction {
                assert!(frame.nlq.is_none() && frame.nlq_header.is_none());
            }
        }
    }
});
