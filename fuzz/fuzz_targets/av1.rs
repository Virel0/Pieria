//! Reads any bytes as an AV1 stream the way a decoder would: split into temporal units in the
//! low overhead format, and again in the length delimited format of annex B, every sequence
//! header read in full. Nothing panics; every OBU lies within the data, its payload after its
//! header; a sequence header that reads has a profile, operating points, order hint bits and a
//! bit depth within their ranges.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_headers::av1::{Obu, annex_b, kind, obus_within, parse_sequence, temporal_units};

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_elements: 1 << 12,
        ..Limits::default()
    };
    if let Ok(units) = temporal_units(data, &limits) {
        for unit in units {
            if let Ok(obus) = obus_within(unit, &limits) {
                check(&obus, unit.len());
            }
        }
    }
    if let Ok(units) = annex_b(data, &limits) {
        for unit in units {
            check(&unit, data.len());
        }
    }
});

fn check(obus: &[Obu<'_>], len: usize) {
    for o in obus {
        assert!(o.offset < o.payload_offset && o.payload_offset + o.payload.len() <= len);
        if o.obu_type != kind::SEQUENCE_HEADER {
            continue;
        }
        let Ok(s) = parse_sequence(o.payload) else { continue };
        assert!(s.seq_profile <= 2);
        assert!((1..=32).contains(&s.operating_points.len()));
        assert!(s.order_hint_bits() <= 8);
        assert!(matches!(s.color_config.bit_depth(), 8 | 10 | 12));
    }
}
