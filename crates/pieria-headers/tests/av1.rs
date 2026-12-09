//! Reads every OBU in the streams `tests/files/av1/make.sh` made with ffmpeg's libsvtav1, and
//! checks each field against what ffmpeg's `trace_headers` filter printed for the same OBU; then
//! reads them a temporal unit at a time as a decoder does, and checks the frames shown against
//! those ffprobe put out, and the same streams rewritten: in the length delimited format, with
//! frame OBUs split into headers, redundant copies and a tile group per tile, and with layers.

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
    Frame, FrameHeader, FrameType, GlobalMotion, MOST_SLOTS, Obu, PRIMARY_REF_NONE, Refs,
    SequenceHeader, Stream, annex_b, kind, obus_within, parse_frame_header, parse_sequence,
    parse_tile_group, temporal_units,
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

/// Reads every OBU of `data` with the parsers alone: frame headers against the reference
/// slots, which each frame updates once its last tile group is read (7.4).
fn read_data(data: &[u8]) -> Read {
    let limits = Limits::default();
    let mut refs = Refs::default();
    let mut units = Vec::new();
    let mut headers: Vec<FrameHeader> = Vec::new();
    let mut sequence: Option<SequenceHeader> = None;
    let mut next_tile = 0;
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
                next_tile = 0;
                if h.show_existing_frame {
                    refs.update(&h, s);
                } else if obu.obu_type == kind::FRAME {
                    let bytes = usize::try_from(h.header_bits.div_ceil(8)).unwrap();
                    let g =
                        parse_tile_group(&obu.payload[bytes..], 0, &h, 0, true, &limits).unwrap();
                    units.push((
                        "Tile Group",
                        fields::tile_group(&g, h.tile_info.num_tiles()),
                    ));
                    assert_eq!(u32::from(g.tg_end) + 1, h.tile_info.num_tiles());
                    refs.update(&h, s);
                }
                headers.push(h);
            }
            kind::TILE_GROUP => {
                let h = headers.last().unwrap();
                let g = parse_tile_group(obu.payload, 0, h, next_tile, false, &limits).unwrap();
                next_tile = g.tg_end + 1;
                units.push((
                    "Tile Group",
                    fields::tile_group(&g, h.tile_info.num_tiles()),
                ));
                if u32::from(next_tile) == h.tile_info.num_tiles() {
                    refs.update(h, sequence.as_ref().unwrap());
                }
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

/// A stream's temporal units, each read by a [`Stream`].
fn decoded(data: &[u8]) -> Vec<(Vec<u8>, Vec<Frame>)> {
    let limits = Limits::default();
    let mut stream = Stream::new();
    temporal_units(data, &limits)
        .unwrap()
        .into_iter()
        .map(|tu| (tu.to_vec(), stream.temporal_unit(tu, &limits).unwrap()))
        .collect()
}

/// The frames shown, one line each as `make.sh` writes ffprobe's: the temporal unit, whether
/// it is a key frame, its picture type and its size.
fn shown(units: &[(Vec<u8>, Vec<Frame>)]) -> Vec<String> {
    let mut lines = Vec::new();
    for (tu, (_, frames)) in units.iter().enumerate() {
        for s in frames.iter().filter_map(|f| f.shown.as_ref()) {
            let (key, kind) = match s.frame_type {
                FrameType::Key => (1, "I"),
                FrameType::IntraOnly => (0, "I"),
                FrameType::Inter => (0, "P"),
                FrameType::Switch => (0, "p"),
            };
            lines.push(format!("{tu} {key} {kind} {}x{}", s.width, s.height));
        }
    }
    lines
}

fn headers(units: &[(Vec<u8>, Vec<Frame>)]) -> Vec<FrameHeader> {
    units
        .iter()
        .flat_map(|(_, frames)| frames.iter().map(|f| f.header.clone()))
        .collect()
}

/// Each frame's tiles, as bytes.
fn tile_data(units: &[(Vec<u8>, Vec<Frame>)]) -> Vec<Vec<Vec<u8>>> {
    let mut all = Vec::new();
    for (tu, frames) in units {
        for f in frames {
            all.push(
                f.tiles
                    .iter()
                    .map(|t| tu[t.offset..t.offset + t.size].to_vec())
                    .collect(),
            );
        }
    }
    all
}

#[test]
fn frames_shown_match_ffprobe() {
    let mut count = 0;
    for name in STREAMS {
        let units = decoded(&file(name));
        let text = std::fs::read_to_string(path(&format!("{name}.frames"))).unwrap();
        let theirs: Vec<&str> = text.lines().collect();
        assert_eq!(shown(&units), theirs, "{name}");
        count += theirs.len();
        assert_eq!(headers(&units), read(name).headers, "{name}: headers");
        for (tu, frames) in &units {
            assert_eq!(
                frames.iter().filter(|f| f.shown.is_some()).count(),
                1,
                "{name}"
            );
            let obus = obus_within(tu, &Limits::default()).unwrap();
            for f in frames.iter().filter(|f| !f.header.show_existing_frame) {
                assert_eq!(
                    f.tiles.len(),
                    f.header.tile_info.num_tiles() as usize,
                    "{name}"
                );
                // Tiles follow each other, the last ending its OBU.
                for pair in f.tiles.windows(2) {
                    assert!(pair[0].offset + pair[0].size <= pair[1].offset, "{name}");
                }
                let last = f.tiles.last().unwrap();
                let end = last.offset + last.size;
                assert!(
                    obus.iter()
                        .any(|o| o.payload_offset + o.payload.len() == end),
                    "{name}"
                );
            }
        }
    }
    assert!(count > 100, "{count}");
}

#[test]
fn the_length_delimited_format_gives_the_same_frames() {
    let limits = Limits::default();
    for name in ["access", "tiles", "switch"] {
        let data = file(name);
        let low = decoded(&data);
        let packed = rewrite::annex_b(&data);
        let mut stream = Stream::new();
        let mut units = Vec::new();
        for unit in annex_b(&packed, &limits).unwrap() {
            units.push((packed.clone(), stream.obus(&unit, &limits).unwrap()));
        }
        assert_eq!(headers(&units), headers(&low), "{name}");
        assert_eq!(tile_data(&units), tile_data(&low), "{name}");
        assert_eq!(shown(&units), shown(&low), "{name}");
    }
}

#[test]
fn split_frames_redundant_headers_and_tile_groups_give_the_same_frames() {
    for name in ["tiles", "access", "grain"] {
        let data = file(name);
        let whole = decoded(&data);
        let split = decoded(&rewrite::split_frames(&data));
        assert_eq!(headers(&split), headers(&whole), "{name}");
        assert_eq!(tile_data(&split), tile_data(&whole), "{name}");
        assert_eq!(shown(&split), shown(&whole), "{name}");
    }
}

#[test]
fn refuses_redundant_headers_unlike_the_frame_header() {
    let data = rewrite::split_frames(&file("tiles"));
    let limits = Limits::default();
    let mut units: Vec<Vec<u8>> = temporal_units(&data, &limits)
        .unwrap()
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect();
    // The first redundant frame header's first payload byte, flipped.
    let first = &mut units[0];
    let at = obus_within(first, &limits)
        .unwrap()
        .iter()
        .find(|o| o.obu_type == kind::REDUNDANT_FRAME_HEADER)
        .unwrap()
        .payload_offset;
    first[at] ^= 0x40;
    let mut stream = Stream::new();
    assert!(stream.temporal_unit(first, &limits).is_err());
    // The unit refused, the stream is as it was before it: its sequence header is lost with
    // it, so the next unit's frames have none.
    assert!(stream.sequence().is_none());
    assert!(stream.temporal_unit(&units[1], &limits).is_err());
    assert!(stream.temporal_unit(&units[0], &limits).is_err());
}

#[test]
fn a_random_access_skips_to_the_next_key_frame() {
    let limits = Limits::default();
    let access = file("access");
    let units = temporal_units(&access, &limits).unwrap();
    let cut = decoded(&file("cut"));
    let key = units
        .iter()
        .position(|u| *u == cut[0].0.as_slice())
        .unwrap();
    let mut stream = Stream::new();
    // The sequence header first, as an MP4 sample entry's av1C gives it.
    let first = obus_within(units[0], &limits).unwrap();
    let sh: Vec<Obu<'_>> = first
        .into_iter()
        .filter(|o| o.obu_type == kind::SEQUENCE_HEADER)
        .collect();
    assert!(stream.obus(&sh, &limits).unwrap().is_empty());
    for unit in &units[3..key] {
        assert!(stream.temporal_unit(unit, &limits).unwrap().is_empty());
    }
    let rest: Vec<_> = units[key..]
        .iter()
        .map(|u| (u.to_vec(), stream.temporal_unit(u, &limits).unwrap()))
        .collect();
    assert_eq!(headers(&rest), headers(&cut));
    assert_eq!(shown(&rest), shown(&cut));

    // Without a sequence header, a frame is refused.
    assert!(Stream::new().temporal_unit(units[3], &limits).is_err());
}

#[test]
fn picture_buffer_slots_follow_the_reference_slots() {
    for name in ["access", "intra", "switch", "cut"] {
        // The order hint of the frame decoded into each picture buffer slot.
        let mut held: [Option<u8>; MOST_SLOTS] = [None; MOST_SLOTS];
        for (_, frames) in decoded(&file(name)) {
            for f in frames {
                let h = &f.header;
                if let Some(d) = &f.decode {
                    let slot = usize::from(d.slot);
                    assert!(slot < MOST_SLOTS, "{name}");
                    assert!(d.stored.iter().all(|(s, _)| *s != d.slot), "{name}: in use");
                    for (stored, frame) in &d.stored {
                        assert_eq!(held[usize::from(*stored)], Some(frame.order_hint), "{name}");
                    }
                    if let Some(refs) = d.references {
                        for (i, r) in refs.iter().enumerate() {
                            assert_eq!(held[usize::from(*r)], Some(h.order_hints[i + 1]), "{name}");
                        }
                    }
                    held[slot] = Some(h.order_hint);
                }
                if let Some(s) = &f.shown {
                    assert_eq!(
                        held[usize::from(s.slot)],
                        Some(s.order_hint),
                        "{name}: shown"
                    );
                }
            }
        }
    }
}

#[test]
fn layers_outside_the_operating_point_are_dropped() {
    let limits = Limits::default();
    let data = file("access");
    let plain = decoded(&data);
    // Temporal layer 0 of spatial layer 0, with a copy of every frame in temporal layer 1.
    let layered = decoded(&rewrite::layers(&data, 0x101));
    assert_eq!(headers(&layered), headers(&plain));
    assert_eq!(shown(&layered), shown(&plain));
    // Two spatial layers aren't decoded.
    let spatial = rewrite::layers(&data, 0x301);
    let first = temporal_units(&spatial, &limits).unwrap()[0];
    assert!(Stream::new().temporal_unit(first, &limits).is_err());
}

#[test]
fn a_new_sequence_header_waits_for_its_key_frame() {
    let limits = Limits::default();
    let access = file("access");
    let units = temporal_units(&access, &limits).unwrap();
    let grain = file("grain");
    let first = obus_within(temporal_units(&grain, &limits).unwrap()[0], &limits).unwrap();
    let other: Vec<Obu<'_>> = first
        .into_iter()
        .filter(|o| o.obu_type == kind::SEQUENCE_HEADER)
        .collect();
    let mut stream = Stream::new();
    for unit in &units[..5] {
        assert!(!stream.temporal_unit(unit, &limits).unwrap().is_empty());
    }
    // grain's 10-bit sequence header: access's frames after it have no references to use.
    stream.obus(&other, &limits).unwrap();
    for unit in &units[5..12] {
        assert!(stream.temporal_unit(unit, &limits).unwrap().is_empty());
    }
    // access's second key frame, with its sequence header, starts again.
    let cut = decoded(&file("cut"));
    let rest: Vec<_> = units[12..]
        .iter()
        .map(|u| (u.to_vec(), stream.temporal_unit(u, &limits).unwrap()))
        .collect();
    assert_eq!(shown(&rest), shown(&cut));
}

#[test]
fn a_unit_refused_partway_stores_none_of_its_frames() {
    let limits = Limits::default();
    let data = file("motion");
    let units = temporal_units(&data, &limits).unwrap();
    // Unit 1 with its last frame OBU replaced by one cut short.
    let obus = obus_within(units[1], &limits).unwrap();
    let last = obus
        .iter()
        .rposition(|o| o.obu_type == kind::FRAME)
        .unwrap();
    assert!(last > 1, "frames come before the one replaced");
    let mut broken = units[1][..obus[last].offset].to_vec();
    broken.extend([0x32, 0x01, 0x10]);
    let mut stream = Stream::new();
    stream.temporal_unit(units[0], &limits).unwrap();
    let (refs, pictures) = (stream.refs().clone(), stream.pictures());
    assert!(stream.temporal_unit(&broken, &limits).is_err());
    assert_eq!((stream.refs(), stream.pictures()), (&refs, pictures));
    // Read again whole, the unit gives the frames it gives to a stream that never saw it cut.
    let whole = decoded(&data);
    assert_eq!(stream.temporal_unit(units[1], &limits).unwrap(), whole[1].1);
}
