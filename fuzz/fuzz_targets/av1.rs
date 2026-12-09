//! Reads any bytes as an AV1 stream the way a decoder handing tiles to a GPU would: split into
//! temporal units in the low overhead format, and again in the length delimited format of annex
//! B, each unit's OBUs read by a `Stream` with its sequence header, frame headers, tile groups
//! and reference slots. Nothing panics; every frame read has tiles that cover it, within limits
//! and within its temporal unit; sizes within what a sequence header can give, and superres
//! only shrinking; film grain points within their counts; and picture buffer slots below the most a
//! stream holds, a frame never decoded into a slot a reference keeps.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_headers::av1::{
    Frame, MOST_SLOTS, SequenceHeader, Stream, annex_b, kind, obus_within, parse_sequence,
    temporal_units,
};

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_elements: 1 << 12,
        ..Limits::default()
    };
    if let Ok(units) = temporal_units(data, &limits) {
        let mut stream = Stream::new();
        for unit in units {
            if let Ok(obus) = obus_within(unit, &limits) {
                for o in obus.iter().filter(|o| o.obu_type == kind::SEQUENCE_HEADER) {
                    if let Ok(s) = parse_sequence(o.payload) {
                        check_sequence(&s);
                    }
                }
            }
            if let Ok(frames) = stream.temporal_unit(unit, &limits) {
                check(&stream, &frames, unit.len());
            }
        }
    }
    if let Ok(units) = annex_b(data, &limits) {
        let mut stream = Stream::new();
        for unit in units {
            if let Ok(frames) = stream.obus(&unit, &limits) {
                check(&stream, &frames, data.len());
            }
        }
    }
});

fn check_sequence(s: &SequenceHeader) {
    assert!(s.seq_profile <= 2);
    assert!((1..=32).contains(&s.operating_points.len()));
    assert!(s.order_hint_bits() <= 8);
    assert!(matches!(s.color_config.bit_depth(), 8 | 10 | 12));
}

fn check(stream: &Stream, frames: &[Frame], len: usize) {
    if stream.sequence().is_none() {
        assert!(frames.is_empty());
        return;
    }
    for f in frames {
        let h = &f.header;
        if let Some(s) = &f.shown {
            assert!(usize::from(s.slot) < MOST_SLOTS);
        }
        if h.show_existing_frame {
            assert!(f.decode.is_none() && f.tiles.is_empty());
            continue;
        }
        // A sequence header later in the unit may have replaced the one the frame was read with,
        // so sizes are checked against the largest any can give.
        let size = &h.size;
        assert!(size.upscaled_width <= 1 << 16 && size.frame_height <= 1 << 16);
        assert!(size.frame_width <= size.upscaled_width && size.frame_width > 0);
        assert_eq!(size.mi_cols, 2 * size.frame_width.div_ceil(8));
        let t = &h.tile_info;
        assert!((1..=64).contains(&t.tile_cols) && (1..=64).contains(&t.tile_rows));
        assert_eq!(t.mi_col_starts.len(), usize::from(t.tile_cols) + 1);
        assert_eq!(t.mi_row_starts.len(), usize::from(t.tile_rows) + 1);
        assert!(t.mi_col_starts.windows(2).all(|w| w[0] < w[1]));
        assert!(t.mi_row_starts.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(t.mi_col_starts.last(), Some(&size.mi_cols));
        assert_eq!(t.mi_row_starts.last(), Some(&size.mi_rows));
        assert_eq!(f.tiles.len(), t.num_tiles() as usize);
        assert!(f.tiles.iter().all(|t| t.size > 0 && t.offset + t.size <= len));
        let g = &h.film_grain;
        assert!(g.num_y_points <= 14 && g.num_cb_points <= 10 && g.num_cr_points <= 10);
        let d = f.decode.as_ref().unwrap();
        assert!(usize::from(d.slot) < MOST_SLOTS);
        assert!(d.stored.iter().all(|(s, _)| *s != d.slot && usize::from(*s) < MOST_SLOTS));
        assert_eq!(d.references.is_some(), !h.is_intra());
        for r in d.references.iter().flatten() {
            assert!(d.stored.iter().any(|(s, _)| s == r));
        }
    }
}
