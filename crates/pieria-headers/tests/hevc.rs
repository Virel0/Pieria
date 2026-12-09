//! Reads every parameter set and slice segment header in the streams `tests/files/hevc/make.sh`
//! made with ffmpeg's libx265, and checks each field against what ffmpeg's `trace_headers`
//! filter printed for the same unit, and against what the encoder was asked for.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

#[path = "hevc/fields.rs"]
mod fields;

use std::collections::HashMap;
use std::path::PathBuf;

use pieria_core::Limits;
use pieria_headers::hevc::{
    NalHeader, Pps, SliceHeader, SliceType, Sps, Vps, nal_header, parse_picture, parse_sequence,
    parse_slice_header, parse_video, picture_ids, slice_pps_id,
};
use pieria_headers::nal::annex_b;

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/hevc")
        .join(name)
}

/// A unit as Pieria read it.
enum Unit {
    Vps(Vps),
    Sps(Box<Sps>),
    Pps(Box<Pps>),
    Slice(Box<(SliceHeader, Sps, Pps)>),
}

/// Every parameter set and slice segment in a stream, read in order, each slice with its
/// parameter sets.
fn read(name: &str) -> Vec<Unit> {
    let stream = std::fs::read(path(&format!("{name}.h265"))).unwrap();
    let limits = Limits::default();
    let (mut spss, mut ppss): (HashMap<u8, Sps>, HashMap<u8, Pps>) = Default::default();
    let mut units = Vec::new();
    let mut independent: Option<SliceHeader> = None;
    for nal in annex_b(&stream) {
        match nal_header(nal).unwrap().nal_unit_type {
            NalHeader::VPS => units.push(Unit::Vps(parse_video(nal, &limits).unwrap())),
            NalHeader::SPS => {
                let s = parse_sequence(nal, &limits).unwrap();
                spss.insert(s.sps_seq_parameter_set_id, s.clone());
                units.push(Unit::Sps(Box::new(s)));
            }
            NalHeader::PPS => {
                let (_, sps_id) = picture_ids(nal).unwrap();
                let p = parse_picture(nal, &spss[&sps_id]).unwrap();
                ppss.insert(p.pps_pic_parameter_set_id, p.clone());
                units.push(Unit::Pps(Box::new(p)));
            }
            _ if nal_header(nal).unwrap().is_slice() => {
                let pps = &ppss[&slice_pps_id(nal).unwrap()];
                let sps = &spss[&pps.pps_seq_parameter_set_id];
                let s = parse_slice_header(nal, sps, pps, independent.as_ref(), &limits).unwrap();
                if !s.dependent_slice_segment {
                    independent = Some(s.clone());
                }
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
    bits: u64,
    value: i64,
}

/// The fields of each unit of the kinds `headings` names in a stream's trace.
fn trace(name: &str, headings: &[&str]) -> Vec<Vec<Traced>> {
    let text = std::fs::read_to_string(path(&format!("{name}.trace"))).unwrap();
    let mut units: Vec<(bool, Vec<Traced>)> = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split(' ').collect();
        match parts[..] {
            [position, name, bits, value] if position.parse::<u64>().is_ok() => {
                units.last_mut().unwrap().1.push(Traced {
                    position: position.parse().unwrap(),
                    name: name.to_string(),
                    bits: u64::try_from(bits.len()).unwrap(),
                    value: value.parse().unwrap(),
                });
            }
            _ => units.push((headings.contains(&line), Vec::new())),
        }
    }
    units.into_iter().filter(|u| u.0).map(|u| u.1).collect()
}

/// Checks `ours`, in order, against the traced fields of the same names, also in order; fields
/// only the trace has (those Pieria doesn't keep as sent) are passed over.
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

const UNITS: [&str; 4] = [
    "Video Parameter Set",
    "Sequence Parameter Set",
    "Picture Parameter Set",
    "Slice Segment Header",
];

/// Checks every unit of a stream against its trace, returning them.
fn checked(name: &str) -> Vec<Unit> {
    let units = read(name);
    let traced = trace(name, &UNITS);
    assert_eq!(units.len(), traced.len(), "{name}: units");
    for (i, (unit, t)) in units.iter().zip(&traced).enumerate() {
        let what = format!("{name} unit {i}");
        match unit {
            Unit::Vps(v) => compare(&what, &fields::vps(v), t),
            Unit::Sps(s) => compare(&what, &fields::sps(s), t),
            Unit::Pps(p) => compare(&what, &fields::pps(p), t),
            Unit::Slice(slice) => {
                let (s, sps, pps) = &**slice;
                compare(&what, &fields::slice(s, sps, pps), t);
                // The slice data starts after the header's last alignment bit.
                let last = t.last().unwrap();
                assert!(last.name.starts_with("alignment_bit_equal_to"), "{what}");
                assert_eq!(
                    s.header_bits,
                    last.position + last.bits,
                    "{what}: data start"
                );
            }
        }
    }
    units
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

fn sequence(units: &[Unit]) -> &Sps {
    units
        .iter()
        .find_map(|u| {
            if let Unit::Sps(s) = u {
                Some(&**s)
            } else {
                None
            }
        })
        .unwrap()
}

fn picture(units: &[Unit]) -> &Pps {
    units
        .iter()
        .find_map(|u| {
            if let Unit::Pps(p) = u {
                Some(&**p)
            } else {
                None
            }
        })
        .unwrap()
}

#[test]
fn open_gops_with_weighted_prediction() {
    let units = checked("open-gop");
    let p = picture(&units);
    assert!(p.weighted_pred && p.weighted_bipred);
    let s = sequence(&units);
    assert_eq!(s.profile_tier_level.general.profile_idc, 1);
    assert!(s.short_term_ref_pic_sets.is_empty());
}

#[test]
fn slices_with_wavefronts_on_small_blocks() {
    let units = checked("slices");
    let s = sequence(&units);
    assert_eq!((s.ctb_log2_size(), s.pic_size_in_ctbs()), (4, 16));
    let p = picture(&units);
    assert!(p.entropy_coding_sync_enabled && p.sign_data_hiding_enabled);
    assert!(p.transform_skip_enabled);
    // Asked for tC −2 and β 1.
    let d = p.deblocking.unwrap();
    assert_eq!((d.pps_tc_offset_div2, d.pps_beta_offset_div2), (-2, 1));
}

#[test]
fn main_10_with_hrd_and_colours() {
    let units = checked("main10");
    let s = sequence(&units);
    assert_eq!(s.profile_tier_level.general.profile_idc, 2);
    assert_eq!((s.bit_depth_luma_minus8, s.bit_depth_chroma_minus8), (2, 2));
    assert_eq!(
        s.scaling_lists(),
        Some(pieria_headers::hevc::ScalingLists::DEFAULT)
    );
    let vui = s.vui.as_ref().unwrap();
    assert_eq!(vui.sample_aspect_ratio(), Some((4, 3)));
    let colour = vui.colour().unwrap();
    assert_eq!(
        (colour.primaries, colour.transfer, colour.matrix),
        (9, 16, 9)
    );
    assert_eq!(vui.chroma_sample_loc, Some((2, 2)));
    let hrd = vui.timing.as_ref().unwrap().hrd.as_ref().unwrap();
    assert!(hrd.nal_hrd_parameters_present);
    let p = picture(&units);
    assert_eq!((p.pps_cb_qp_offset, p.pps_cr_qp_offset), (2, -3));
    assert!(p.transquant_bypass_enabled && p.constrained_intra_pred);
    assert!(!s.sample_adaptive_offset_enabled);
}

#[test]
fn three_temporal_sub_layers() {
    let units = checked("sublayers");
    let s = sequence(&units);
    assert_eq!(s.sps_max_sub_layers_minus1, 2);
    assert_eq!(s.sub_layer_ordering.len(), 3);
    assert_eq!(s.profile_tier_level.sub_layers.len(), 2);
    let v = units
        .iter()
        .find_map(|u| if let Unit::Vps(v) = u { Some(v) } else { None })
        .unwrap();
    assert_eq!(v.vps_max_sub_layers_minus1, 2);
}

#[test]
fn reference_picture_sets_in_the_sequence() {
    let units = checked("sps-sets");
    let most = units
        .iter()
        .filter_map(|u| {
            if let Unit::Sps(s) = u {
                Some(s.short_term_ref_pic_sets.len())
            } else {
                None
            }
        })
        .max();
    assert_eq!(most, Some(22));
}

/// The up-right diagonal scan of an `n` by `n` block (6.5.3): each position's (x, y).
fn diagonal(n: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let (mut x, mut y) = (0usize, 0isize);
    while out.len() < n * n {
        while y >= 0 {
            if x < n && (y as usize) < n {
                out.push((x, y as usize));
            }
            y -= 1;
            x += 1;
        }
        y = x as isize;
        x = 0;
    }
    out
}

#[test]
fn scaling_lists_as_the_encoder_was_given_them() {
    let units = checked("scaling");
    let lists = sequence(&units).scaling_lists().unwrap();
    // make.sh counts each list up from a start in raster order: the start is the length of
    // its name's parts, chroma V's the same as chroma U's, inter's one past intra's.
    let start = |inter: bool, size: &str, matrix: usize| {
        let comp = ["LUMA", "CHROMAU", "CHROMAU"][matrix % 3];
        5 + size.len() * 3 + comp.len() + usize::from(inter)
    };
    let expected = |n: usize, s: usize| -> Vec<u8> {
        diagonal(n)
            .into_iter()
            .map(|(x, y)| u8::try_from(s + y * n + x).unwrap())
            .collect()
    };
    for m in 0..6 {
        let inter = m >= 3;
        assert_eq!(
            lists.list_4x4[m].to_vec(),
            expected(4, start(inter, "4X4", m)),
            "4x4 {m}"
        );
        assert_eq!(
            lists.list_8x8[m].to_vec(),
            expected(8, start(inter, "8X8", m)),
            "8x8 {m}"
        );
        let s16 = start(inter, "16X16", m);
        assert_eq!(lists.list_16x16[m].to_vec(), expected(8, s16), "16x16 {m}");
        assert_eq!(usize::from(lists.dc_16x16[m]), s16 + 3, "16x16 DC {m}");
    }
    for (i, inter) in [false, true].into_iter().enumerate() {
        let s32 = start(inter, "32X32", 0);
        assert_eq!(lists.list_32x32[i].to_vec(), expected(8, s32), "32x32 {i}");
        assert_eq!(usize::from(lists.dc_32x32[i]), s32 + 3);
    }
}

#[test]
fn slice_headers_as_the_encoder_was_asked() {
    // Three slices a picture, wavefront entry points in those spanning two rows of blocks.
    let units = checked("slices");
    let starts: Vec<u32> = slices(&units)
        .take(3)
        .map(|s| s.slice_segment_address)
        .collect();
    assert_eq!(starts.len(), 3);
    assert!(slices(&units).any(|s| !s.entry_point_offset_minus1.is_empty()));
    assert_eq!(
        slices(&units)
            .filter(|s| s.first_slice_segment_in_pic)
            .count(),
        6
    );
    // Weighted prediction in P and B slices, and RASL pictures after the CRA picture.
    let units = checked("open-gop");
    for kind in [SliceType::P, SliceType::B] {
        assert!(slices(&units).any(|s| s.slice_type == kind && s.pred_weight_table.is_some()));
    }
    assert!(slices(&units).any(|s| s.nal.is_rasl()) && slices(&units).any(|s| s.nal.is_cra()));
    // RADL pictures after an IDR picture.
    let units = checked("main10");
    assert!(slices(&units).any(|s| s.nal.is_radl()));
    // Pictures of sub-layers 1 and 2.
    let units = checked("sublayers");
    let most = slices(&units).map(|s| s.nal.temporal_id).max();
    assert_eq!(most, Some(2));
    // Sets named in the sequence parameter set; elsewhere x265 sends each slice its own.
    let units = checked("sps-sets");
    assert!(
        slices(&units)
            .any(|s| s.short_term_ref_pic_set_sps_flag && s.short_term_ref_pic_set_idx > 0)
    );
    let units = checked("open-gop");
    assert!(slices(&units).any(|s| s.short_term_ref_pic_set.is_some() && s.st_rps_bits > 0));
}
