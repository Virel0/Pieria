//! Reads every OBU in the streams `tests/files/av1/make.sh` made with ffmpeg's libsvtav1, and
//! checks each OBU header and sequence header field against what ffmpeg's `trace_headers` filter
//! printed for the same OBU; then reads the same streams rewritten in the length delimited
//! format.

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
use pieria_headers::av1::{annex_b, kind, obus_within, parse_sequence, temporal_units};

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/av1")
        .join(name)
}

fn file(name: &str) -> Vec<u8> {
    std::fs::read(path(&format!("{name}.obu"))).unwrap()
}

/// Each OBU part's heading and fields; none for the frame headers and tile groups not read
/// here.
type Units = Vec<(&'static str, Option<Vec<(String, i64)>>)>;

/// Reads every OBU header and sequence header of `data`.
fn read(data: &[u8]) -> Units {
    let mut units = Vec::new();
    for obu in obus_within(data, &Limits::default()).unwrap() {
        units.push(("OBU header", Some(fields::obu_header(&obu, true))));
        match obu.obu_type {
            kind::SEQUENCE_HEADER => {
                let s = parse_sequence(obu.payload).unwrap();
                units.push(("Sequence Header", Some(fields::sequence(&s))));
            }
            kind::TEMPORAL_DELIMITER => units.push(("Temporal Delimiter", Some(Vec::new()))),
            kind::FRAME_HEADER => units.push(("Frame Header", None)),
            kind::FRAME => {
                units.push(("Frame Header", None));
                units.push(("Tile Group", None));
            }
            other => panic!("an unexpected OBU type {other}"),
        }
    }
    units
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

/// Fields `trace_headers` prints that carry nothing Pieria keeps: padding.
const PASSED_OVER: [&str; 3] = ["trailing_one_bit", "trailing_zero_bit", "zero_bit"];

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
        assert_eq!(*value, t.value, "{what}: {name} at bit {}", t.position);
    }
    if let Some((name, _)) = ours.next() {
        panic!("{what}: {name} isn't in the trace");
    }
}

/// Checks every OBU header and sequence header of a stream against its trace, returning the
/// number of fields compared.
fn checked(name: &str) -> usize {
    let units = read(&file(name));
    let traced = trace(name);
    assert_eq!(units.len(), traced.len(), "{name}: OBU parts");
    let mut count = 0;
    for (i, ((heading, ours), (theirs, t))) in units.iter().zip(&traced).enumerate() {
        let what = format!("{name} part {i} ({heading})");
        assert_eq!(heading, theirs, "{what}");
        if let Some(ours) = ours {
            compare(&what, ours, t);
            count += ours.len();
        }
    }
    count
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
fn every_obu_and_sequence_header_field_matches_the_trace() {
    let mut fields = 0;
    for name in STREAMS {
        fields += checked(name);
    }
    assert!(fields > 2_000, "{fields}");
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
