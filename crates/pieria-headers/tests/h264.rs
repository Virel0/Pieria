//! Reads every parameter set and slice header in the streams `tests/files/h264/make.sh` made
//! with ffmpeg's libx264, and checks each field against what ffmpeg's `trace_headers` filter
//! printed for the same unit, and against what the encoder was asked for. Picture order counts
//! are checked against the order ffprobe outputs the frames in.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

#[path = "h264/fields.rs"]
mod fields;

use std::collections::HashMap;
use std::path::PathBuf;

use pieria_core::Limits;
use pieria_headers::h264::{
    PicOrderCntState, Pps, RefPicMarking, ScalingLists, SliceHeader, SliceKind, Sps, parse_picture,
    parse_sequence, parse_slice_header, picture_ids, slice_pps_id,
};
use pieria_headers::nal::annex_b;

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/h264")
        .join(name)
}

/// A unit as Pieria read it.
enum Unit {
    Sps(Sps),
    Pps(Pps),
    Slice(Box<(SliceHeader, Sps, Pps)>),
}

/// Every parameter set and slice in a stream, read in order, each slice with its sequence's
/// parameter set.
fn read(name: &str) -> Vec<Unit> {
    let stream = std::fs::read(path(&format!("{name}.h264"))).unwrap();
    let limits = Limits::default();
    let (mut spss, mut ppss) = (HashMap::new(), HashMap::new());
    let mut units = Vec::new();
    for nal in annex_b(&stream) {
        match nal[0] & 0x1F {
            7 => {
                let s = parse_sequence(nal, &limits).unwrap();
                spss.insert(s.seq_parameter_set_id, s.clone());
                units.push(Unit::Sps(s));
            }
            8 => {
                let (_, sps_id) = picture_ids(nal).unwrap();
                let p = parse_picture(nal, &spss[&sps_id], &limits).unwrap();
                ppss.insert(p.pic_parameter_set_id, p.clone());
                units.push(Unit::Pps(p));
            }
            1 | 5 => {
                let pps: &Pps = &ppss[&slice_pps_id(nal).unwrap()];
                let sps: &Sps = &spss[&pps.seq_parameter_set_id];
                let s = parse_slice_header(nal, sps, pps, &limits).unwrap();
                units.push(Unit::Slice(Box::new((s, sps.clone(), pps.clone()))));
            }
            other => panic!("{name}: an unexpected NAL unit type {other}"),
        }
    }
    units
}

/// A field `trace_headers` printed: its bit position, name, bits and value.
struct Traced {
    position: u64,
    name: String,
    bits: usize,
    value: i64,
}

/// The fields of each unit in a stream's trace.
fn trace(name: &str) -> Vec<Vec<Traced>> {
    let text = std::fs::read_to_string(path(&format!("{name}.trace"))).unwrap();
    let mut units: Vec<Vec<Traced>> = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split(' ').collect();
        match parts[..] {
            [position, name, bits, value] if position.parse::<u64>().is_ok() => {
                units.last_mut().unwrap().push(Traced {
                    position: position.parse().unwrap(),
                    name: name.to_string(),
                    bits: bits.len(),
                    value: value.parse().unwrap(),
                });
            }
            _ => units.push(Vec::new()),
        }
    }
    units
}

/// Checks `ours`, in order, against the traced fields of the same names, also in order; fields
/// only the trace has (those Pieria doesn't keep) are passed over.
fn compare(what: &str, ours: &[(String, i64)], traced: &[Traced]) {
    let mut at = 0;
    for (name, value) in ours {
        let found = traced[at..].iter().position(|t| &t.name == name);
        let Some(offset) = found else {
            panic!("{what}: {name} isn't in the trace after field {at}");
        };
        at += offset;
        assert_eq!(
            traced[at].value, *value,
            "{what}: {name} at bit {}",
            traced[at].position
        );
        at += 1;
    }
}

/// Checks every unit of a stream against its trace, returning the units.
fn checked(name: &str) -> Vec<Unit> {
    let units = read(name);
    let traced = trace(name);
    let mut spss = HashMap::new();
    assert_eq!(units.len(), traced.len(), "{name}: units");
    for (i, (unit, t)) in units.iter().zip(&traced).enumerate() {
        let what = format!("{name} unit {i}");
        match unit {
            Unit::Sps(s) => {
                compare(&what, &fields::sps(s), t);
                spss.insert(s.seq_parameter_set_id, s);
            }
            Unit::Pps(p) => {
                let extended = t.iter().any(|f| f.name == "transform_8x8_mode_flag");
                let sps = spss[&p.seq_parameter_set_id];
                compare(&what, &fields::pps(p, sps, extended), t);
            }
            Unit::Slice(slice) => {
                let (s, sps, pps) = &**slice;
                compare(&what, &fields::slice(s, sps, pps), t);
                // The slice data starts where the last header field ends, before any CABAC
                // alignment bits.
                let last = t
                    .iter()
                    .rev()
                    .find(|f| f.name != "cabac_alignment_one_bit")
                    .unwrap();
                let end = last.position + u64::try_from(last.bits).unwrap();
                assert_eq!(s.header_bits, end, "{what}: where the slice data starts");
                assert!(s.data_bit_offset >= s.header_bits, "{what}");
            }
        }
    }
    units
}

/// The kinds of a stream's pictures in output order, by their picture order counts, as
/// ffprobe's letters.
fn output_order(units: &[Unit]) -> String {
    let mut state = PicOrderCntState::new();
    let mut pictures = Vec::new();
    for unit in units {
        if let Unit::Slice(slice) = unit
            && slice.0.first_mb_in_slice == 0
        {
            let (s, sps, _) = &**slice;
            let poc = state.next(sps, s).unwrap();
            let letter = match s.kind() {
                SliceKind::I => 'I',
                SliceKind::P => 'P',
                SliceKind::B => 'B',
                other => panic!("{other:?}"),
            };
            pictures.push((poc.picture(), letter));
        }
    }
    pictures.sort_unstable();
    pictures.into_iter().map(|(_, letter)| letter).collect()
}

fn frames(name: &str) -> String {
    std::fs::read_to_string(path(&format!("{name}.frames"))).unwrap()
}

fn sequence(units: &[Unit]) -> &Sps {
    units
        .iter()
        .find_map(|u| if let Unit::Sps(s) = u { Some(s) } else { None })
        .unwrap()
}

fn picture(units: &[Unit]) -> &Pps {
    units
        .iter()
        .find_map(|u| if let Unit::Pps(p) = u { Some(p) } else { None })
        .unwrap()
}

fn slices(units: &[Unit]) -> impl Iterator<Item = &SliceHeader> {
    units.iter().filter_map(|u| {
        if let Unit::Slice(s) = u {
            Some(&s.0)
        } else {
            None
        }
    })
}

#[test]
fn baseline_with_two_slices_and_cropping() {
    // Asked for: 60x44, Baseline, two slices a picture, constrained intra prediction, two
    // references, no B-frames.
    let units = checked("baseline");
    let s = sequence(&units);
    assert_eq!((s.profile_idc, s.cropped_size()), (66, (60, 44)));
    assert_eq!((s.pic_order_cnt.idc(), s.max_num_ref_frames), (2, 2));
    assert_eq!(s.crop, Some([0, 2, 0, 2]));
    let p = picture(&units);
    assert!(!p.entropy_coding_mode && p.constrained_intra_pred);
    let starts: Vec<u32> = slices(&units).map(|s| s.first_mb_in_slice).collect();
    assert_eq!(starts.len(), 6, "two slices in each of three pictures");
    assert!(starts.chunks(2).all(|pair| pair[0] == 0 && pair[1] > 0));
    // ffprobe: I P P; type 2 counts follow decoding order.
    assert_eq!(output_order(&units), frames("baseline"));
}

#[test]
fn main_with_weights_reordering_and_pyramid_b_frames() {
    // Asked for: CABAC, two B-frames, B-pyramid, three references, explicit P weights on a
    // fade in, a VBR NAL HRD at 400 kbit/s with an 800 kbit buffer.
    let units = checked("main");
    let s = sequence(&units);
    assert_eq!((s.profile_idc, s.pic_order_cnt.idc()), (77, 0));
    let hrd = s.vui.as_ref().unwrap().nal_hrd.clone().unwrap();
    let schedule = hrd.schedules[0];
    let rate = (u64::from(schedule.bit_rate_value_minus1) + 1) << (6 + hrd.bit_rate_scale);
    let size = (u64::from(schedule.cpb_size_value_minus1) + 1) << (4 + hrd.cpb_size_scale);
    assert_eq!((rate, size, schedule.cbr), (400_000, 800_000, false));
    let p = picture(&units);
    assert!(p.entropy_coding_mode && p.weighted_pred);
    assert_eq!(p.weighted_bipred_idc, 2, "x264's implicit B weights");
    let all: Vec<&SliceHeader> = slices(&units).collect();
    assert!(all.iter().any(|s| {
        s.pred_weight_table
            .as_ref()
            .is_some_and(|t| t.l0.iter().any(|w| w.luma.is_some()))
    }));
    assert!(
        all.iter().any(|s| !s.modifications_l0.is_empty()),
        "duplicated references"
    );
    assert!(
        all.iter()
            .any(|s| s.kind() == SliceKind::B && s.nal_ref_idc != 0),
        "a B reference"
    );
    assert!(
        all.iter()
            .any(|s| matches!(s.dec_ref_pic_marking, Some(RefPicMarking::Adaptive(_))))
    );
    // ffprobe: I P B B P P.
    assert_eq!(output_order(&units), frames("main"));
}

/// 4x4 and 8x8 zig-zag scans: raster position by scan index (8.5.6, figures 8-8 and 8-9).
const ZIGZAG_4X4: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
const ZIGZAG_8X8: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// The list x264 was given counting up from `start` in raster order, in scan order.
fn counted<const N: usize>(start: u8, zigzag: &[usize; N]) -> [u8; N] {
    zigzag.map(|raster| start + u8::try_from(raster).unwrap())
}

#[test]
fn high_with_its_own_scaling_matrices() {
    // Asked for: 8x8 transforms, deblocking offsets -2 and 1, and matrices counting up from
    // 3, 5, 7, 9 (4x4 intra Y and chroma, inter Y and chroma), 20 and 30 (8x8 intra, inter).
    let units = checked("high");
    let s = sequence(&units);
    assert_eq!(
        s.scaling, None,
        "x264 sends its matrices in the picture parameter set"
    );
    let p = picture(&units);
    assert!(p.transform_8x8_mode);
    let lists = p.scaling_lists(s);
    let [y, c, py, pc] = [3, 5, 7, 9].map(|start| counted(start, &ZIGZAG_4X4));
    assert_eq!(lists.list_4x4, [y, c, c, py, pc, pc]);
    let [intra, inter] = [20, 30].map(|start| counted(start, &ZIGZAG_8X8));
    assert_eq!(lists.list_8x8[..2], [intra, inter]);
    let m = p.scaling.unwrap();
    assert_eq!(m.use_default, 0);
    for s in slices(&units) {
        assert_eq!(
            (s.slice_alpha_c0_offset_div2, s.slice_beta_offset_div2),
            (-2, 1)
        );
    }
    assert_eq!(output_order(&units), frames("high"));
}

#[test]
fn high_4_4_4_falls_back_to_luma_lists_for_chroma() {
    // Asked for: 4:4:4 at 10 bits, 8x8 matrices counting up from 40 (intra) and 50 (inter),
    // flat 4x4 ones; x264 sends the luma 8x8 lists only, so chroma's fall back to them.
    let units = checked("high444");
    let s = sequence(&units);
    assert_eq!((s.profile_idc, s.chroma_format_idc), (244, 3));
    assert_eq!((s.bit_depth_luma_minus8, s.bit_depth_chroma_minus8), (2, 2));
    let p = picture(&units);
    let m = p.scaling.unwrap();
    assert_eq!(m.present & 0xF00, 0, "no chroma 8x8 lists sent");
    let [intra, inter] = [40, 50].map(|start| counted(start, &ZIGZAG_8X8));
    assert_eq!(m.lists.list_8x8, [intra, inter, intra, inter, intra, inter]);
    assert_eq!(m.lists.list_4x4, ScalingLists::FLAT.list_4x4);
    assert_eq!(output_order(&units), frames("high444"));
}

#[test]
fn interlaced_frames_with_macroblock_pairs() {
    // Asked for: interlaced 64x64, top field first, two B-frames: x264 codes MBAFF frames.
    let units = checked("mbaff");
    let s = sequence(&units);
    assert!(!s.frame_mbs_only && s.mb_adaptive_frame_field);
    assert_eq!((s.frame_height_in_mbs(), s.cropped_size()), (4, (64, 64)));
    assert!(picture(&units).bottom_field_pic_order_in_frame_present);
    let mut state = PicOrderCntState::new();
    for slice in slices(&units) {
        let poc = state.next(s, slice).unwrap();
        let (top, bottom) = (poc.top.unwrap(), poc.bottom.unwrap());
        assert_eq!(bottom - top, slice.delta_pic_order_cnt_bottom);
    }
    // ffprobe: I B B P.
    assert_eq!(output_order(&units), frames("mbaff"));
}

#[test]
fn lists_left_out_fall_back_to_the_default_matrices() {
    // x264 was given H.264's default matrices, as the spec prints them (raster order), and
    // left those lists out as equal to its own defaults; the rest are flat.
    #[rustfmt::skip]
    let (intra4, inter4) = (
        [6, 13, 20, 28, 13, 20, 28, 32, 20, 28, 32, 37, 28, 32, 37, 42],
        [10, 14, 20, 24, 14, 20, 24, 27, 20, 24, 27, 30, 24, 27, 30, 34],
    );
    #[rustfmt::skip]
    let (intra8, inter8) = (
        [6, 10, 13, 16, 18, 23, 25, 27, 10, 11, 16, 18, 23, 25, 27, 29,
         13, 16, 18, 23, 25, 27, 29, 31, 16, 18, 23, 25, 27, 29, 31, 33,
         18, 23, 25, 27, 29, 31, 33, 36, 23, 25, 27, 29, 31, 33, 36, 38,
         25, 27, 29, 31, 33, 36, 38, 40, 27, 29, 31, 33, 36, 38, 40, 42],
        [9, 13, 15, 17, 19, 21, 22, 24, 13, 13, 17, 19, 21, 22, 24, 25,
         15, 17, 19, 21, 22, 24, 25, 27, 17, 19, 21, 22, 24, 25, 27, 28,
         19, 21, 22, 24, 25, 27, 28, 30, 21, 22, 24, 25, 27, 28, 30, 32,
         22, 24, 25, 27, 28, 30, 32, 33, 24, 25, 27, 28, 30, 32, 33, 35],
    );
    let scan4 = |raster: [u8; 16]| ZIGZAG_4X4.map(|i| raster[i]);
    let scan8 = |raster: [u8; 64]| ZIGZAG_8X8.map(|i| raster[i]);
    let units = checked("defaults-a");
    let m = picture(&units).scaling.unwrap();
    assert_eq!(m.present & 1 << 3, 0, "inter Y 4x4 left out");
    assert_eq!(m.present & 1 << 6, 0, "intra Y 8x8 left out");
    assert_eq!(
        (m.lists.list_4x4[3], m.lists.list_8x8[0]),
        (scan4(inter4), scan8(intra8))
    );
    let units = checked("defaults-b");
    let m = picture(&units).scaling.unwrap();
    assert_eq!(
        m.present & (1 | 1 << 7),
        0,
        "intra Y 4x4 and inter Y 8x8 left out"
    );
    assert_eq!(
        (m.lists.list_4x4[0], m.lists.list_8x8[1]),
        (scan4(intra4), scan8(inter8))
    );
}
