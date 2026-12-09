//! Frame headers built bit by bit, for what the test streams' encoder never sends: explicit
//! tiles, short reference signaling, loop filter deltas, frame IDs, a decoder model, film grain
//! loaded from a reference, and the headers a decoder must refuse.

use super::*;
use crate::av1::refs::RefFrame;
use crate::av1::sequence::{
    DecoderModelInfo, OperatingParameters, OperatingPoint, TimingInfo, blank,
};
use crate::test_bits::pack;

/// A 256x128 sequence of 64x64 superblocks, 4:2:0 8-bit, with 3-bit order hints and none of
/// the optional tools, so each header holds only what a test puts in it.
fn sequence() -> SequenceHeader {
    let mut s = blank(0, false, false);
    s.operating_points.push(OperatingPoint {
        operating_point_idc: 0,
        seq_level_idx: 0,
        seq_tier: 0,
        operating_parameters_info: None,
        initial_display_delay_minus_1: None,
    });
    s.frame_width_bits_minus_1 = 7;
    s.frame_height_bits_minus_1 = 7;
    s.max_frame_width_minus_1 = 255;
    s.max_frame_height_minus_1 = 127;
    s.enable_order_hint = true;
    s.order_hint_bits_minus_1 = 2;
    s.seq_choose_screen_content_tools = false;
    s.seq_force_screen_content_tools = 0;
    s
}

/// Fields, most significant bit first.
#[derive(Default)]
struct Bits(Vec<(u64, u32)>);

impl Bits {
    fn f(&mut self, value: u64, width: u32) -> &mut Self {
        self.0.push((value, width));
        self
    }

    fn flag(&mut self, value: bool) -> &mut Self {
        self.f(u64::from(value), 1)
    }

    /// `su(1 + 6)`.
    fn su7(&mut self, value: i64) -> &mut Self {
        self.f(u64::try_from(value & 0x7F).unwrap(), 7)
    }

    fn bytes(&self) -> Vec<u8> {
        let mut all = self.0.clone();
        all.push((1, 1)); // trailing_one_bit
        pack(&all)
    }

    /// A shown key frame's start: its type, `disable_cdf_update` 0, no size override, its order
    /// hint, the frame's own size and `disable_frame_end_update_cdf` 0.
    fn key(&mut self, order_hint: u64) -> &mut Self {
        self.f(0, 1).f(0, 2).flag(true); // show_existing_frame, KEY_FRAME, show_frame
        self.flag(false).flag(false).f(order_hint, 3);
        self.flag(false).flag(false) // render_and_frame_size_different, disable_frame_end_…
    }

    /// From the quantizer to the end, with no deltas, segmentation or loop filter, for a frame
    /// of `base_q_idx` 1: the coded tile info first if `tiles`.
    fn rest(&mut self, tiles: bool, inter: bool) -> &mut Self {
        if tiles {
            self.flag(true).flag(false).flag(false); // uniform, one column, one row
        }
        self.f(1, 8).f(0, 3).flag(false); // base_q_idx, no DC/AC deltas, no qmatrix
        self.flag(false).flag(false); // segmentation_enabled, delta_q_present
        self.f(0, 6).f(0, 6).f(0, 3).flag(false); // loop filter off, no deltas
        self.flag(false); // tx_mode_select
        if inter {
            self.flag(false); // reference_select
        }
        self.flag(false); // reduced_tx_set
        if inter {
            self.f(0, 7); // is_global for each reference
        }
        self
    }
}

/// Reference slots holding 256x128 frames with these order hints.
fn refs(hints: [u8; 8]) -> Refs {
    let mut refs = Refs::default();
    for (slot, hint) in refs.slots.iter_mut().zip(hints) {
        *slot = RefFrame {
            valid: true,
            upscaled_width: 256,
            frame_width: 256,
            frame_height: 128,
            render_width: 256,
            render_height: 128,
            mi_cols: 64,
            mi_rows: 32,
            frame_type: FrameType::Inter,
            subsampling_x: true,
            subsampling_y: true,
            bit_depth: 8,
            showable_frame: true,
            order_hint: hint,
            ..RefFrame::default()
        };
    }
    refs
}

fn parse(bits: &Bits, seq: &SequenceHeader, refs: &Refs) -> Result<FrameHeader, Error> {
    parse_frame_header(&bits.bytes(), seq, refs, 0, 0)
}

#[test]
fn reads_a_plain_key_frame() {
    let seq = sequence();
    let mut b = Bits::default();
    b.key(0).rest(true, false);
    let h = parse(&b, &seq, &Refs::default()).unwrap();
    assert_eq!(h.frame_type, FrameType::Key);
    assert!(h.show_frame && h.error_resilient_mode && !h.showable_frame);
    assert_eq!(
        (h.refresh_frame_flags, h.primary_ref_frame),
        (0xFF, PRIMARY_REF_NONE)
    );
    assert_eq!((h.size.frame_width, h.size.frame_height), (256, 128));
    assert_eq!((h.size.mi_cols, h.size.mi_rows), (64, 32));
    assert_eq!(h.tile_info.num_tiles(), 1);
    assert_eq!(h.tile_info.mi_col_starts, [0, 64]);
    assert_eq!(
        h.loop_filter.loop_filter_ref_deltas,
        [1, 0, 0, 0, -1, 0, -1, -1]
    );
    assert_eq!(h.tx_mode, 1);
    assert_eq!(
        h.header_bits,
        u64::from(b.0.iter().map(|f| f.1).sum::<u32>())
    );
}

#[test]
fn reads_tiles_of_explicit_sizes() {
    let seq = sequence();
    let mut b = Bits::default();
    b.key(0);
    // Columns of 1 and 3 superblocks (ns(4) of 0, then ns(3) of 2), rows of 1 and 1 (ns(2)
    // of 0, then ns(1), which takes no bits); context_update_tile_id 3, 2-byte tile sizes.
    b.flag(false)
        .f(0, 2)
        .f(1, 1)
        .f(1, 1)
        .f(0, 1)
        .f(3, 2)
        .f(1, 2);
    b.rest(false, false);
    let t = parse(&b, &seq, &Refs::default()).unwrap().tile_info;
    assert!(!t.uniform_tile_spacing_flag);
    assert_eq!((t.tile_cols, t.tile_rows), (2, 2));
    assert_eq!((t.tile_cols_log2, t.tile_rows_log2), (1, 1));
    assert_eq!(t.mi_col_starts, [0, 16, 64]);
    assert_eq!(t.mi_row_starts, [0, 16, 32]);
    assert_eq!(t.width_in_sbs_minus_1, [0, 2]);
    assert_eq!(t.height_in_sbs_minus_1, [0, 0]);
    assert_eq!(
        (t.context_update_tile_id, t.tile_size_bytes_minus_1),
        (3, 1)
    );
}

#[test]
fn works_out_uniform_tiles() {
    let seq = sequence();
    let mut b = Bits::default();
    // Two more columns (to the most, 4, so no stop bit) and one more row (likewise).
    b.key(0)
        .flag(true)
        .flag(true)
        .flag(true)
        .flag(true)
        .f(5, 3)
        .f(0, 2);
    b.rest(false, false);
    let t = parse(&b, &seq, &Refs::default()).unwrap().tile_info;
    assert_eq!((t.tile_cols, t.tile_rows), (4, 2));
    assert_eq!(t.mi_col_starts, [0, 16, 32, 48, 64]);
    assert_eq!(t.width_in_sbs_minus_1, [0; 4]);
    assert_eq!(t.context_update_tile_id, 5);
}

/// An inter frame shown, with order hint 4, no primary reference frame, refreshing slot 0.
fn inter_start(b: &mut Bits) -> &mut Bits {
    b.f(0, 1).f(1, 2).flag(true).flag(false); // INTER_FRAME, shown, not error resilient
    b.flag(false).flag(false).f(4, 3).f(7, 3).f(1, 8)
}

#[test]
fn sets_references_from_short_signaling() {
    let seq = sequence();
    let refs = refs([3, 2, 1, 0, 6, 5, 7, 3]);
    let mut b = Bits::default();
    inter_start(&mut b).flag(true).f(0, 3).f(3, 3); // LAST from slot 0, GOLDEN from slot 3
    b.flag(false); // render_and_frame_size_different
    b.flag(true).flag(true).flag(false).flag(false); // hp mvs, switchable filter, no motion modes
    b.flag(true).flag(false).flag(false); // tiles: uniform, one column, one row
    b.f(1, 8).f(0, 3).flag(false).flag(false).flag(false); // quantizer, segmentation, deltas
    b.f(0, 6).f(0, 6).f(0, 3).flag(false).flag(false); // loop filter, tx_mode_select
    b.flag(true).flag(true).flag(false).f(0, 7); // reference_select, skip_mode_present, …
    let h = parse(&b, &seq, &refs).unwrap();
    assert!(h.frame_refs_short_signaling);
    // ALTREF the latest backward reference, BWDREF and ALTREF2 the earliest ones left, LAST2
    // and LAST3 the latest forward ones left: slot 7 (hint 3), then slot 1 (hint 2).
    assert_eq!(h.ref_frame_idx, [0, 7, 1, 3, 5, 4, 6]);
    assert_eq!(h.order_hints, [0, 3, 3, 2, 0, 5, 6, 7]);
    assert_eq!(
        h.ref_frame_sign_bias,
        [false, false, false, false, false, true, true, true]
    );
    assert_eq!(h.skip_mode_frame, [1, 5]);
    assert!(h.skip_mode_present && h.reference_select);
    assert_eq!(h.interpolation_filter, 4);
}

#[test]
fn refuses_short_signaling_of_a_later_frame() {
    let seq = sequence();
    let refs = refs([5, 2, 1, 0, 6, 5, 7, 3]);
    let mut b = Bits::default();
    inter_start(&mut b).flag(true).f(0, 3).f(3, 3).flag(false);
    assert!(parse(&b, &seq, &refs).is_err());
}

#[test]
fn reads_loop_filter_and_quantizer_deltas() {
    let seq = sequence();
    let mut b = Bits::default();
    b.key(0).flag(true).flag(false).flag(false);
    b.f(10, 8).f(0, 3).flag(false).flag(false); // quantizer, no segmentation
    b.flag(true).f(2, 2).flag(true).f(1, 2).flag(true); // delta_q and delta_lf
    b.f(10, 6).f(12, 6).f(3, 6).f(4, 6).f(2, 3); // levels and sharpness
    b.flag(true).flag(true); // loop_filter_delta_enabled, loop_filter_delta_update
    b.flag(true).su7(-5).f(0, 6).flag(true).su7(7); // INTRA_FRAME, then ALTREF_FRAME
    b.flag(false).flag(true).su7(-2); // mode deltas
    b.flag(true).flag(false); // tx_mode_select, reduced_tx_set
    let h = parse(&b, &seq, &Refs::default()).unwrap();
    assert!(h.delta_q_present && h.delta_lf_present && h.delta_lf_multi);
    assert_eq!((h.delta_q_res, h.delta_lf_res), (2, 1));
    let l = h.loop_filter;
    assert_eq!(l.loop_filter_level, [10, 12, 3, 4]);
    assert_eq!(l.loop_filter_ref_deltas, [-5, 0, 0, 0, -1, 0, -1, 7]);
    assert_eq!(l.loop_filter_mode_deltas, [0, -2]);
    assert_eq!(
        l.update_ref_delta,
        [true, false, false, false, false, false, false, true]
    );
    assert_eq!(h.tx_mode, 2);
}

/// [`sequence`] with 8-bit frame IDs (4-bit deltas), and a decoder model with 7-bit
/// presentation times and 5-bit removal times for its one operating point.
fn timed() -> SequenceHeader {
    let mut s = sequence();
    s.frame_id_numbers_present = true;
    s.delta_frame_id_length_minus_2 = 2;
    s.additional_frame_id_length_minus_1 = 3;
    s.timing_info = Some(TimingInfo {
        num_units_in_display_tick: 1,
        time_scale: 24,
        equal_picture_interval: false,
        num_ticks_per_picture_minus_1: 0,
    });
    s.decoder_model_info = Some(DecoderModelInfo {
        buffer_delay_length_minus_1: 4,
        num_units_in_decoding_tick: 1,
        buffer_removal_time_length_minus_1: 4,
        frame_presentation_time_length_minus_1: 6,
    });
    if let Some(p) = s.operating_points.first_mut() {
        p.operating_parameters_info = Some(OperatingParameters {
            decoder_buffer_delay: 1,
            encoder_buffer_delay: 1,
            low_delay_mode: false,
        });
    }
    s
}

#[test]
fn reads_frame_ids_and_decoder_model_times_and_checks_references_by_id() {
    let seq = timed();
    let mut b = Bits::default();
    b.f(0, 1).f(0, 2).flag(true).f(100, 7); // key frame, shown, presentation time 100
    b.flag(false).f(200, 8).flag(false).f(0, 3); // current_frame_id 200, order hint 0
    b.flag(true).f(17, 5); // buffer_removal_time 17
    b.flag(false).flag(false).rest(true, false);
    let key = parse(&b, &seq, &Refs::default()).unwrap();
    assert_eq!(key.frame_presentation_time, Some(100));
    assert_eq!(key.current_frame_id, 200);
    assert_eq!(key.buffer_removal_time, [Some(17)]);
    let mut refs = Refs::default();
    refs.update(&key, &seq);
    assert_eq!(refs.prev_frame_id, Some(200));

    // An inter frame, frame ID 203, all references slot 0 at a distance of 3 (delta 2).
    let inter = |delta: u64| {
        let mut b = Bits::default();
        b.f(0, 1)
            .f(1, 2)
            .flag(true)
            .f(101, 7)
            .flag(false)
            .flag(false);
        b.f(203, 8).flag(false).f(1, 3).f(7, 3).flag(false).f(0, 8);
        b.flag(false);
        for _ in 0..7 {
            b.f(0, 3).f(delta, 4);
        }
        b.flag(false).flag(false).flag(true).flag(false); // size, mvs, filter, motion modes
        b.flag(false).rest(true, true);
        b
    };
    let h = parse(&inter(2), &seq, &refs).unwrap();
    assert_eq!(h.expected_frame_id, [200; 7]);
    assert_eq!(h.delta_frame_id_minus_1, [2; 7]);
    assert_eq!(h.buffer_removal_time, Vec::<Option<u32>>::new());
    assert!(
        parse(&inter(3), &seq, &refs).is_err(),
        "frame ID 199 in slot 0"
    );
}

/// A film grain sequence: [`sequence`] with `film_grain_params_present`.
fn grainy() -> SequenceHeader {
    let mut s = sequence();
    s.film_grain_params_present = true;
    s
}

#[test]
fn loads_film_grain_from_a_reference() {
    let seq = grainy();
    let mut refs = refs([3, 2, 1, 0, 6, 5, 7, 3]);
    if let Some(slot) = refs.slots.get_mut(2) {
        slot.film_grain = FilmGrain {
            apply_grain: true,
            grain_seed: 9,
            update_grain: true,
            num_y_points: 1,
            point_y_value: [16; 14],
            ..FilmGrain::NONE
        };
    }
    let grain = |slot: u64| {
        let mut b = Bits::default();
        inter_start(&mut b)
            .flag(false)
            .f(2, 3)
            .f(1, 3)
            .f(3, 3)
            .f(4, 3)
            .f(5, 3)
            .f(6, 3)
            .f(7, 3);
        b.flag(false)
            .flag(false)
            .flag(true)
            .flag(false)
            .flag(false)
            .rest(true, true);
        b.flag(true).f(1234, 16).flag(false).f(slot, 3); // apply_grain, seed, load from slot
        b
    };
    let g = parse(&grain(2), &seq, &refs).unwrap().film_grain;
    assert!(g.apply_grain && !g.update_grain);
    assert_eq!((g.grain_seed, g.film_grain_params_ref_idx), (1234, 2));
    assert_eq!((g.num_y_points, g.point_y_value[0]), (1, 16));
    assert!(
        parse(&grain(0), &seq, &refs).is_err(),
        "slot 0 isn't a reference"
    );
}

#[test]
fn reads_film_grain_in_full() {
    let seq = grainy();
    let mut b = Bits::default();
    b.key(0).rest(true, false);
    b.flag(true).f(7, 16); // apply_grain, grain_seed; a key frame always updates
    b.f(2, 4).f(10, 8).f(20, 8).f(40, 8).f(30, 8); // two luma points
    b.flag(false)
        .f(1, 4)
        .f(0, 8)
        .f(5, 8)
        .f(1, 4)
        .f(255, 8)
        .f(6, 8); // one point each
    b.f(1, 2).f(1, 2); // grain_scaling_minus_8, ar_coeff_lag 1: 4 luma, 5 chroma coefficients
    for i in 0..14 {
        b.f(120 + i, 8);
    }
    b.f(2, 2)
        .f(1, 2)
        .f(1, 8)
        .f(2, 8)
        .f(3, 9)
        .f(4, 8)
        .f(5, 8)
        .f(6, 9)
        .flag(true)
        .flag(false);
    let g = parse(&b, &seq, &Refs::default()).unwrap().film_grain;
    assert_eq!(
        (g.num_y_points, g.num_cb_points, g.num_cr_points),
        (2, 1, 1)
    );
    assert_eq!(&g.point_y_value[..2], [10, 40]);
    assert_eq!(&g.ar_coeffs_y_plus_128[..4], [120, 121, 122, 123]);
    assert_eq!(&g.ar_coeffs_cb_plus_128[..5], [124, 125, 126, 127, 128]);
    assert_eq!(&g.ar_coeffs_cr_plus_128[..5], [129, 130, 131, 132, 133]);
    assert_eq!((g.cb_offset, g.cr_offset, g.overlap_flag), (3, 6, true));
}

#[test]
fn refuses_what_the_specification_rules_out() {
    let seq = sequence();
    let refs = refs([0; 8]);

    // An intra-only frame refreshing every slot.
    let mut b = Bits::default();
    b.f(0, 1)
        .f(2, 2)
        .flag(true)
        .flag(false)
        .flag(false)
        .flag(false)
        .f(0, 3)
        .f(0xFF, 8);
    assert!(parse(&b, &seq, &refs).is_err());

    // A frame larger than the sequence's largest.
    let mut b = Bits::default();
    b.f(0, 1)
        .f(0, 2)
        .flag(true)
        .flag(false)
        .flag(true)
        .f(0, 3)
        .f(255, 8)
        .f(128, 8);
    assert!(parse(&b, &seq, &refs).is_err());

    // An inter frame referring to an empty slot.
    let mut empty = refs.clone();
    if let Some(slot) = empty.slots.get_mut(4) {
        slot.valid = false;
    }
    let mut b = Bits::default();
    inter_start(&mut b)
        .flag(false)
        .f(0, 3)
        .f(0, 3)
        .f(0, 3)
        .f(0, 3)
        .f(4, 3);
    assert!(parse(&b, &seq, &empty).is_err());

    // show_existing_frame of a frame not marked showable.
    let mut hidden = refs.clone();
    if let Some(slot) = hidden.slots.get_mut(1) {
        slot.showable_frame = false;
    }
    let mut b = Bits::default();
    b.f(1, 1).f(1, 3);
    assert!(parse(&b, &seq, &hidden).is_err());
    assert!(parse(&b, &seq, &refs).is_ok());

    // Cut short anywhere.
    let mut b = Bits::default();
    b.key(0).rest(true, false);
    let whole = b.bytes();
    for n in 0..whole.len() - 1 {
        assert!(parse_frame_header(&whole[..n], &seq, &Refs::default(), 0, 0).is_err());
    }
}

#[test]
fn works_out_relative_distances() {
    let seq = sequence();
    let refs = Refs::default();
    let cx = Context {
        seq: &seq,
        refs: &refs,
        hints: [0; 8],
    };
    assert_eq!(cx.relative_dist(1, 7), 2);
    assert_eq!(cx.relative_dist(7, 1), -2);
    assert_eq!(cx.relative_dist(0, 4), -4);
    assert_eq!(cx.relative_dist(3, 3), 0);
}

#[test]
fn refuses_a_frame_id_against_a_longer_one_from_before() {
    // 3-bit frame IDs, while the slots' last ID came from a sequence with longer ones.
    let mut seq = sequence();
    seq.frame_id_numbers_present = true;
    let mut refs = refs([0; 8]);
    refs.prev_frame_id = Some(1000);
    let mut b = Bits::default();
    b.f(0, 1).f(1, 2).flag(true).flag(false).flag(false).f(1, 3); // inter, current_frame_id 1
    b.flag(false).f(1, 3).f(7, 3).f(0, 8);
    assert!(parse(&b, &seq, &refs).is_err());
}
