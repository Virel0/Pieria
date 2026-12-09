//! Reads any bytes as an AV1 stream the way a decoder would: split into OBUs in the low overhead
//! format, and again in the length delimited format of annex B, every sequence header read in
//! full and every frame header read against it and the reference slots, which each frame read
//! then updates. Nothing panics; a sequence header that reads has a profile, operating points,
//! order hint bits and a bit depth within their ranges; a frame header that reads has a size
//! within the sequence's largest, superres only shrinking, tiles covering the frame, film grain
//! points within their counts, and references in valid slots.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_headers::av1::{
    FrameHeader, Obu, Refs, SequenceHeader, annex_b, kind, obus_within, parse_frame_header,
    parse_sequence,
};

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_elements: 1 << 12,
        ..Limits::default()
    };
    if let Ok(obus) = obus_within(data, &limits) {
        read(&obus);
    }
    if let Ok(units) = annex_b(data, &limits) {
        read(&units.concat());
    }
});

fn read(obus: &[Obu<'_>]) {
    let mut sequence: Option<SequenceHeader> = None;
    let mut refs = Refs::default();
    for o in obus {
        match o.obu_type {
            kind::SEQUENCE_HEADER => {
                let Ok(s) = parse_sequence(o.payload) else { continue };
                assert!(s.seq_profile <= 2);
                assert!((1..=32).contains(&s.operating_points.len()));
                assert!(s.order_hint_bits() <= 8);
                assert!(matches!(s.color_config.bit_depth(), 8 | 10 | 12));
                if sequence.as_ref() != Some(&s) {
                    refs = Refs::default();
                }
                sequence = Some(s);
            }
            kind::FRAME | kind::FRAME_HEADER => {
                let Some(s) = &sequence else { continue };
                let Ok(h) = parse_frame_header(o.payload, s, &refs, o.temporal_id, o.spatial_id)
                else {
                    continue;
                };
                check(&h, s, &refs, o.payload.len());
                refs.update(&h, s);
            }
            _ => {}
        }
    }
}

fn check(h: &FrameHeader, s: &SequenceHeader, refs: &Refs, len: usize) {
    assert!(h.header_bits <= 8 * len as u64);
    if h.show_existing_frame {
        assert!(refs.slot(h.frame_to_show_map_idx).valid);
        return;
    }
    let size = &h.size;
    assert!(size.upscaled_width <= u32::from(s.max_frame_width_minus_1) + 1);
    assert!(size.frame_height <= u32::from(s.max_frame_height_minus_1) + 1);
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
    let g = &h.film_grain;
    assert!(g.num_y_points <= 14 && g.num_cb_points <= 10 && g.num_cr_points <= 10);
    if !h.is_intra() {
        assert!(h.ref_frame_idx.iter().all(|&i| refs.slot(i).valid));
    }
}
