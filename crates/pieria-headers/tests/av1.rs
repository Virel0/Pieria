//! Reads every OBU in the streams `tests/files/av1/make.sh` made with ffmpeg's libsvtav1, and
//! checks each field against what ffmpeg's `trace_headers` filter printed for the same OBU; then
//! reads the same streams rewritten in the length delimited format.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

#[path = "av1/fields.rs"]
mod fields;
#[path = "av1/rewrite.rs"]
mod rewrite;

use std::path::PathBuf;

use pieria_core::Limits;
use pieria_headers::av1::{
    FrameHeader, FrameType, GlobalMotion, PRIMARY_REF_NONE, Refs, SequenceHeader, annex_b, kind,
    obus_within, parse_frame_header, parse_sequence, temporal_units,
};

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/av1")
        .join(name)
}

fn file(name: &str) -> Vec<u8> {
    std::fs::read(path(&format!("{name}.obu"))).unwrap()
}

/// A stream read whole, OBU by OBU: each OBU part's heading and fields, and each frame
/// header in decoding order.
struct Read {
    units: Vec<(&'static str, Vec<(String, i64)>)>,
    headers: Vec<FrameHeader>,
}

fn read(name: &str) -> Read {
    read_data(&file(name))
}

/// Reads every OBU of `data`: frame headers against the reference slots, which each frame
/// updates once it is read (7.4). These streams send each frame in one frame OBU.
fn read_data(data: &[u8]) -> Read {
    let limits = Limits::default();
    let mut refs = Refs::default();
    let mut units = Vec::new();
    let mut headers: Vec<FrameHeader> = Vec::new();
    let mut sequence: Option<SequenceHeader> = None;
    for obu in obus_within(data, &limits).unwrap() {
        units.push(("OBU header", fields::obu_header(&obu, true)));
        match obu.obu_type {
            kind::SEQUENCE_HEADER => {
                let s = parse_sequence(obu.payload).unwrap();
                units.push(("Sequence Header", fields::sequence(&s)));
                sequence = Some(s);
            }
            kind::TEMPORAL_DELIMITER => units.push(("Temporal Delimiter", Vec::new())),
            kind::FRAME_HEADER | kind::FRAME => {
                let s = sequence.as_ref().unwrap();
                let h = parse_frame_header(obu.payload, s, &refs, obu.temporal_id, obu.spatial_id)
                    .unwrap();
                let prev = prev_gm_params(&h, &refs);
                units.push(("Frame Header", fields::frame(&h, s, &prev)));
                if h.show_existing_frame {
                    refs.update(&h, s);
                } else if obu.obu_type == kind::FRAME {
                    let bytes = usize::try_from(h.header_bits.div_ceil(8)).unwrap();
                    let start = fields::tile_group_start(&obu.payload[bytes..], &h);
                    units.push(("Tile Group", start));
                    refs.update(&h, s);
                }
                headers.push(h);
            }
            other => panic!("an unexpected OBU type {other}"),
        }
    }
    Read { units, headers }
}

/// `PrevGmParams` for a frame header: the primary reference frame's, or the identity's.
fn prev_gm_params(h: &FrameHeader, refs: &Refs) -> [[i32; 6]; 8] {
    if h.primary_ref_frame == PRIMARY_REF_NONE {
        GlobalMotion::default().gm_params
    } else {
        refs.slot(h.ref_frame_idx[usize::from(h.primary_ref_frame)])
            .gm_params
    }
}

/// A field `trace_headers` printed: its bit position, name and value.
struct Traced {
    position: u64,
    name: String,
    value: i64,
}

/// The headings and fields of each OBU part in a stream's trace.
fn trace(name: &str) -> Vec<(String, Vec<Traced>)> {
    let text = std::fs::read_to_string(path(&format!("{name}.trace"))).unwrap();
    let mut units: Vec<(String, Vec<Traced>)> = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split(' ').collect();
        match parts[..] {
            [position, name, _, value] if position.parse::<u64>().is_ok() => {
                units.last_mut().unwrap().1.push(Traced {
                    position: position.parse().unwrap(),
                    name: name.to_string(),
                    value: value.parse().unwrap(),
                });
            }
            _ => units.push((line.to_string(), Vec::new())),
        }
    }
    units
}

/// Fields `trace_headers` prints that carry nothing Pieria keeps: padding, and the bits of a
/// subexponential code whose value is printed after them.
const PASSED_OVER: [&str; 6] = [
    "trailing_one_bit",
    "trailing_zero_bit",
    "zero_bit",
    "subexp_more_bits",
    "subexp_bits",
    "subexp_final_bits",
];

/// Checks `ours` against the traced fields: every traced field but those passed over must be
/// the next of ours, with the same value.
fn compare(what: &str, ours: &[(String, i64)], traced: &[Traced]) {
    let mut ours = ours.iter();
    for t in traced {
        if PASSED_OVER.contains(&t.name.as_str()) {
            continue;
        }
        let Some((name, value)) = ours.next() else {
            panic!("{what}: {} at bit {} is missing", t.name, t.position);
        };
        assert_eq!(name, &t.name, "{what}: at bit {}", t.position);
        if *value != fields::ANY {
            assert_eq!(*value, t.value, "{what}: {name} at bit {}", t.position);
        }
    }
    if let Some((name, _)) = ours.next() {
        panic!("{what}: {name} isn't in the trace");
    }
}

/// Checks every OBU of a stream against its trace. Returns the stream read and the number of
/// fields compared.
fn checked(name: &str) -> (Read, usize) {
    let read = read(name);
    let traced = trace(name);
    assert_eq!(read.units.len(), traced.len(), "{name}: OBU parts");
    let mut count = 0;
    for (i, ((heading, ours), (theirs, t))) in read.units.iter().zip(&traced).enumerate() {
        let what = format!("{name} part {i} ({heading})");
        assert_eq!(heading, theirs, "{what}");
        compare(&what, ours, t);
        count += ours.len();
    }
    (read, count)
}

/// The streams `make.sh` made.
const STREAMS: [&str; 12] = [
    "access",
    "cut",
    "intra",
    "switch",
    "grain",
    "superres",
    "segments",
    "tiles",
    "restoration",
    "motion",
    "still",
    "timing",
];

#[test]
fn every_field_matches_the_trace() {
    let mut fields = 0;
    for name in STREAMS {
        fields += checked(name).1;
    }
    assert!(fields > 10_000, "{fields}");
}

#[test]
fn the_streams_have_the_sequence_headers_they_were_made_with() {
    let sequence = |name: &str| {
        let data = file(name);
        let obus = obus_within(&data, &Limits::default()).unwrap();
        let o = obus
            .iter()
            .find(|o| o.obu_type == kind::SEQUENCE_HEADER)
            .unwrap();
        parse_sequence(o.payload).unwrap()
    };
    let still = sequence("still");
    assert!(still.reduced_still_picture_header && still.still_picture);
    let timing = sequence("timing").timing_info.unwrap();
    assert_eq!(
        (timing.num_units_in_display_tick, timing.time_scale),
        (1, 24)
    );
    assert_eq!(sequence("grain").color_config.bit_depth(), 10);
    assert!(sequence("grain").film_grain_params_present);
    assert!(sequence("superres").enable_superres);
}

#[test]
fn the_length_delimited_format_gives_the_same_obus() {
    let limits = Limits::default();
    for name in STREAMS {
        let data = file(name);
        let packed = rewrite::annex_b(&data);
        let units = annex_b(&packed, &limits).unwrap();
        let low = temporal_units(&data, &limits).unwrap();
        assert_eq!(units.len(), low.len(), "{name}");
        for (unit, tu) in units.iter().zip(low) {
            let obus = obus_within(tu, &limits).unwrap();
            let ours: Vec<_> = unit.iter().map(|o| (o.obu_type, o.payload)).collect();
            let theirs: Vec<_> = obus.iter().map(|o| (o.obu_type, o.payload)).collect();
            assert_eq!(ours, theirs, "{name}");
            for o in unit {
                assert_eq!(
                    &packed[o.payload_offset..o.payload_offset + o.payload.len()],
                    o.payload
                );
            }
        }
    }
}

#[test]
fn hidden_frames_are_shown_later() {
    let r = read("access");
    let hidden = r.headers.iter().filter(|h| !h.show_frame).count();
    let existing = r.headers.iter().filter(|h| h.show_existing_frame).count();
    assert!(hidden >= 10 && existing >= 10, "{hidden} {existing}");
    // Seven references, in four different slots in some frames: the most SVT-AV1 was seen to
    // use on these pictures.
    assert!(r.headers.iter().any(|h| {
        let mut slots = h.ref_frame_idx.to_vec();
        slots.sort_unstable();
        slots.dedup();
        !h.is_intra() && slots.len() == 4
    }));
}

#[test]
fn the_streams_use_the_tools_they_were_made_for() {
    let any = |name: &str, test: &dyn Fn(&FrameHeader) -> bool| read(name).headers.iter().any(test);
    assert!(any("intra", &|h| h.frame_type == FrameType::IntraOnly));
    assert!(any("switch", &|h| h.frame_type == FrameType::Switch
        && h.ref_order_hint.is_some()));
    assert!(any("switch", &|h| h.size.found_ref.is_some()));
    assert!(any("grain", &|h| h.film_grain.apply_grain
        && h.film_grain.num_cb_points > 0));
    assert!(any("superres", &|h| h.size.use_superres
        && h.size.frame_width < h.size.upscaled_width));
    assert!(any("segments", &|h| h.segmentation.segmentation_enabled
        && h.segmentation.last_active_seg_id > 0));
    assert!(any("tiles", &|h| h.tile_info.tile_cols == 4
        && h.tile_info.tile_rows == 2));
    assert!(any("restoration", &|h| h.loop_restoration.uses_chroma_lr));
    assert!(any("motion", &|h| h
        .global_motion
        .gm_type
        .iter()
        .any(|&t| t != 0)));
    assert!(any("access", &|h| h.delta_q_present));
}
