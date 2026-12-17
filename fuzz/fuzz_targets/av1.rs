//! Reads any bytes as an AV1 stream the way a decoder handing tiles to a GPU would: split into
//! temporal units in the low overhead format, and again in the length delimited format of annex
//! B, each unit's OBUs read by a `Stream` with its sequence header, frame headers, tile groups
//! and reference slots. Nothing panics; every frame read has tiles that cover it, within limits
//! and within its temporal unit; sizes within what a sequence header can give, and superres
//! only shrinking; film grain points within their counts; and picture buffer slots below the
//! most a stream holds, a frame never decoded into a slot a reference keeps. A unit refused
//! leaves the stream as it was before it, and every picture buffer slot a frame refers to or
//! shows holds a frame the stream returned, the one the reference slots say. The same bytes as
//! a sequence header get an AV1 configuration record around them only when they read as one.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_headers::av1::{
    Frame, MOST_SLOTS, Refs, SequenceHeader, Stream, annex_b, kind, obus, obus_within,
    parse_av1_config, parse_sequence, temporal_units, write_av1_config,
};

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_elements: 1 << 12,
        ..Limits::default()
    };
    if let Ok(units) = temporal_units(data, &limits) {
        let mut stream = Stream::new();
        let mut held = Held::default();
        for unit in units {
            if let Ok(obus) = obus_within(unit, &limits) {
                for o in obus.iter().filter(|o| o.obu_type == kind::SEQUENCE_HEADER) {
                    if let Ok(s) = parse_sequence(o.payload) {
                        check_sequence(&s);
                    }
                }
            }
            let before = snapshot(&stream);
            match stream.temporal_unit(unit, &limits) {
                Ok(frames) => {
                    check(&stream, &frames, unit.len());
                    held.follow(&frames);
                }
                Err(_) => assert!(snapshot(&stream) == before),
            }
        }
    }
    if let Ok(units) = annex_b(data, &limits) {
        let mut stream = Stream::new();
        let mut held = Held::default();
        for unit in units {
            let before = snapshot(&stream);
            match stream.obus(&unit, &limits) {
                Ok(frames) => {
                    check(&stream, &frames, data.len());
                    held.follow(&frames);
                }
                Err(_) => assert!(snapshot(&stream) == before),
            }
        }
    }
    // A configuration record around any bytes taken as a sequence header: refused, or the
    // record's four bytes then the OBU as given, saying what the header says.
    if let Ok(record) = write_av1_config(data) {
        assert_eq!(record.get(4..), Some(data));
        let config = parse_av1_config(&record).unwrap();
        let header = obus(data).unwrap();
        let s = parse_sequence(header[0].payload).unwrap();
        assert_eq!(config.profile, s.seq_profile);
        assert_eq!(config.high_bitdepth, s.color_config.high_bitdepth);
        assert_eq!(
            config.level,
            s.operating_points.first().map_or(0, |p| p.seq_level_idx)
        );
    }
});

/// What a stream keeps between units.
type Snapshot = (Option<SequenceHeader>, Refs, [Option<u8>; 8], u64);

fn snapshot(stream: &Stream) -> Snapshot {
    (
        stream.sequence().cloned(),
        stream.refs().clone(),
        stream.pictures(),
        stream.skipped_frames(),
    )
}

/// The order hint of the frame last decoded into each picture buffer slot, by the frames the
/// stream returned: every slot a frame refers to or shows must hold one of them.
#[derive(Default)]
struct Held([Option<u8>; MOST_SLOTS]);

impl Held {
    fn follow(&mut self, frames: &[Frame]) {
        for f in frames {
            let h = &f.header;
            if let Some(d) = &f.decode {
                for (slot, frame) in &d.stored {
                    assert_eq!(self.0[usize::from(*slot)], Some(frame.order_hint));
                }
                if let Some(refs) = d.references {
                    for (i, r) in refs.iter().enumerate() {
                        assert_eq!(self.0[usize::from(*r)], Some(h.order_hints[i + 1]));
                    }
                }
                self.0[usize::from(d.slot)] = Some(h.order_hint);
            }
            if let Some(s) = &f.shown {
                assert_eq!(self.0[usize::from(s.slot)], Some(s.order_hint));
            }
        }
    }
}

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
