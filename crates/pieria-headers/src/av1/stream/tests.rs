//! Streams built bit by bit, for what the test streams' encoder never writes: a start at a key
//! frame that isn't shown, a frame after the frame its temporal unit shows, and units refused
//! partway.

use super::*;
use crate::test_bits::pack;

/// A temporal delimiter.
const DELIMITER: [u8; 2] = [0x12, 0x00];

/// An OBU of `kind` with a size field, its payload `fields` packed.
fn obu(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![(kind << 3) | 0x02];
    out.push(u8::try_from(payload.len()).unwrap());
    out.extend_from_slice(payload);
    out
}

/// A sequence header for 256x128 frames of 64x64 superblocks, 4:2:0 8-bit, with 3-bit order
/// hints and none of the optional tools.
fn sequence_header() -> Vec<u8> {
    let fields = [
        (0, 3),   // seq_profile
        (0, 3),   // still_picture, reduced_still_picture_header, timing_info_present_flag
        (0, 1),   // initial_display_delay_present_flag
        (0, 5),   // operating_points_cnt_minus_1
        (0, 12),  // operating_point_idc
        (0, 5),   // seq_level_idx
        (7, 4),   // frame_width_bits_minus_1
        (7, 4),   // frame_height_bits_minus_1
        (255, 8), // max_frame_width_minus_1
        (127, 8), // max_frame_height_minus_1
        (0, 8),   // frame IDs, superblocks, filter intra, edge filter, compound, …, dual filter
        (1, 1),   // enable_order_hint
        (0, 2),   // enable_jnt_comp, enable_ref_frame_mvs
        (0, 2),   // seq_choose_screen_content_tools, seq_force_screen_content_tools
        (2, 3),   // order_hint_bits_minus_1
        (0, 3),   // enable_superres, enable_cdef, enable_restoration
        (0, 4),   // high_bitdepth, mono_chrome, color_description_present_flag, color_range
        (0, 2),   // chroma_sample_position
        (0, 2),   // separate_uv_delta_q, film_grain_params_present
        (1, 1),   // trailing_one_bit
    ];
    obu(kind::SEQUENCE_HEADER, &pack(&fields))
}

/// From the tile info to the end of an intra frame's header with nothing optional, or an inter
/// frame's when `inter`.
fn rest(inter: bool) -> Vec<(u64, u32)> {
    let mut f = vec![(0b100, 3), (1, 8), (0, 3), (0, 1), (0, 1), (0, 1)];
    f.extend([(0, 6), (0, 6), (0, 3), (0, 1), (0, 1)]); // loop filter, tx_mode_select
    if inter {
        f.push((0, 1)); // reference_select
    }
    f.push((0, 1)); // reduced_tx_set
    if inter {
        f.push((0, 7)); // is_global for each reference
    }
    f
}

/// A frame OBU: its header `fields`, then one tile of one byte.
fn frame(mut fields: Vec<(u64, u32)>) -> Vec<u8> {
    let bits: u32 = fields.iter().map(|f| f.1).sum();
    fields.push((0, (8 - bits % 8) % 8));
    fields.push((0x55, 8));
    obu(kind::FRAME, &pack(&fields))
}

/// A key frame shown, with order hint 0.
fn shown_key() -> Vec<u8> {
    let mut f = vec![
        (0, 1),
        (0, 2),
        (1, 1),
        (0, 1),
        (0, 1),
        (0, 3),
        (0, 1),
        (0, 1),
    ];
    f.extend(rest(false));
    frame(f)
}

/// A key frame not shown, stored in slot 0.
fn hidden_key() -> Vec<u8> {
    let mut f = vec![(0, 1), (0, 2), (0, 1), (1, 1), (0, 1)]; // showable, not error resilient
    f.extend([(0, 1), (0, 1), (0, 3), (1, 8), (0, 1), (0, 1)]);
    f.extend(rest(false));
    frame(f)
}

/// An inter frame shown, order hint 1, all its references in `slot`, refreshing `refresh`.
fn inter(slot: u64, refresh: u64) -> Vec<u8> {
    let mut f = vec![
        (0, 1),
        (1, 2),
        (1, 1),
        (0, 1),
        (0, 1),
        (0, 1),
        (1, 3),
        (7, 3),
    ];
    f.extend([(refresh, 8), (0, 1)]); // refresh_frame_flags, frame_refs_short_signaling
    f.extend([(slot, 3); 7]);
    f.extend([(0, 1), (0, 1), (1, 1), (0, 1), (0, 1)]); // size, mvs, filter, modes, cdf
    f.extend(rest(true));
    frame(f)
}

/// A frame header OBU showing the frame in slot `idx`.
fn show_existing(idx: u64) -> Vec<u8> {
    obu(kind::FRAME_HEADER, &pack(&[(1, 1), (idx, 3), (1, 1)]))
}

fn unit(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = DELIMITER.to_vec();
    for p in parts {
        out.extend_from_slice(p);
    }
    out
}

fn read(stream: &mut Stream, parts: &[Vec<u8>]) -> Result<Vec<Frame>, Error> {
    stream.temporal_unit(&unit(parts), &Limits::default())
}

#[test]
fn the_units_built_here_read() {
    let mut stream = Stream::new();
    let frames = read(&mut stream, &[sequence_header(), shown_key()]).unwrap();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].tiles.len(), 1);
    let frames = read(&mut stream, &[inter(0, 0x02)]).unwrap();
    assert_eq!(frames[0].header.ref_frame_idx, [0; 7]);
    assert_eq!(stream.skipped_frames(), 0);
}

#[test]
fn a_start_at_a_hidden_key_frame_skips_to_the_frame_showing_it() {
    let mut stream = Stream::new();
    let frames = read(&mut stream, &[sequence_header(), hidden_key()]).unwrap();
    assert!(frames[0].decode.is_some() && frames[0].shown.is_none());
    // Slot 2 holds nothing: the frame is skipped, not refused.
    assert!(read(&mut stream, &[inter(2, 0x02)]).unwrap().is_empty());
    assert_eq!(stream.skipped_frames(), 1);
    let frames = read(&mut stream, &[show_existing(0)]).unwrap();
    let shown = frames[0].shown.as_ref().unwrap();
    assert_eq!(shown.frame_type, FrameType::Key);
    assert!(stream.refs().slots.iter().all(|s| s.valid));
    // Recovered: every slot holds the key frame, and frames after it are read.
    let frames = read(&mut stream, &[inter(2, 0x02)]).unwrap();
    assert!(frames[0].decode.is_some());
    assert_eq!(stream.skipped_frames(), 1);
}

#[test]
fn each_frame_to_decode_says_what_every_reference_slot_held_before_it() {
    let mut stream = Stream::new();
    let frames = read(&mut stream, &[sequence_header(), shown_key()]).unwrap();
    // Nothing is held before the first key frame; it goes into picture buffer slot 0.
    let key = frames[0].decode.as_ref().unwrap();
    assert_eq!((key.slot, key.pictures), (0, [None; 8]));
    // The key frame refreshed every reference slot, so each holds picture buffer slot 0.
    let frames = read(&mut stream, &[inter(0, 0x02)]).unwrap();
    let first = frames[0].decode.as_ref().unwrap();
    assert_eq!((first.slot, first.pictures), (1, [Some(0); 8]));
    // That frame refreshed reference slot 1 only.
    let frames = read(&mut stream, &[inter(1, 0x00)]).unwrap();
    let second = frames[0].decode.as_ref().unwrap();
    let mut held = [Some(0); 8];
    held[1] = Some(1);
    assert_eq!(second.pictures, held);
    assert_eq!(second.references, Some([1; 7]));
}

#[test]
fn a_frame_after_the_shown_frame_of_its_unit_is_refused() {
    let mut stream = Stream::new();
    assert!(read(&mut stream, &[sequence_header(), shown_key(), hidden_key()]).is_err());
    assert!(read(&mut stream, &[sequence_header(), shown_key(), shown_key()]).is_err());
    assert_eq!(stream.sequence(), None);
    assert_eq!(
        read(&mut stream, &[sequence_header(), hidden_key(), shown_key()])
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn a_sequence_changed_after_a_frame_of_its_unit_is_refused() {
    let mut stream = Stream::new();
    read(&mut stream, &[sequence_header(), shown_key()]).unwrap();
    let before = stream.sequence().cloned();
    // Frames up to 128 samples wide instead of 256: `max_frame_width_minus_1` less its top bit,
    // the 42nd bit of the payload.
    let mut other = sequence_header();
    assert_eq!(other[2 + 5] & 0x40, 0x40);
    other[2 + 5] &= !0x40;
    assert!(read(&mut stream, &[inter(0, 0x02), other.clone()]).is_err());
    assert_eq!(stream.sequence(), before.as_ref());
    // The same again after a frame changes nothing, and another starts a unit.
    assert!(read(&mut stream, &[inter(0, 0x02), sequence_header()]).is_ok());
    assert!(read(&mut stream, &[other, shown_key()]).is_ok());
    assert_ne!(stream.sequence(), before.as_ref());
}

/// An inter frame not shown, order hint 1, all its references in slot 0, refreshing slot 3.
fn hidden_inter() -> Vec<u8> {
    let mut f = vec![
        (0, 1),
        (1, 2),
        (0, 1),
        (1, 1),
        (0, 1),
        (0, 1),
        (0, 1),
        (1, 3),
        (7, 3),
    ];
    f.extend([(0x08, 8), (0, 1)]);
    f.extend([(0, 3); 7]);
    f.extend([(0, 1), (0, 1), (1, 1), (0, 1), (0, 1)]);
    f.extend(rest(true));
    frame(f)
}

#[test]
fn a_unit_refused_partway_leaves_the_stream_as_it_was() {
    let mut stream = Stream::new();
    read(&mut stream, &[sequence_header(), shown_key()]).unwrap();
    let (refs, pictures) = (stream.refs().clone(), stream.pictures());
    // A frame read whole, then a frame OBU cut short: the first is stored nowhere either.
    assert!(read(&mut stream, &[hidden_inter(), obu(kind::FRAME, &[0x10])]).is_err());
    assert_eq!((stream.refs(), stream.pictures()), (&refs, pictures));
    // Likewise a unit ending before its frame's last tile: a header without its tile group.
    let mut header = inter(0, 0x02);
    header[0] = (kind::FRAME_HEADER << 3) | 0x02;
    header.truncate(header.len() - 1);
    header[1] -= 1;
    assert!(read(&mut stream, &[hidden_inter(), header]).is_err());
    assert_eq!((stream.refs(), stream.pictures()), (&refs, pictures));
    // And a sequence header refused after a frame.
    assert!(
        read(
            &mut stream,
            &[hidden_inter(), obu(kind::SEQUENCE_HEADER, &[0xE0])]
        )
        .is_err()
    );
    assert_eq!((stream.refs(), stream.pictures()), (&refs, pictures));
    // The stream goes on from where it was.
    assert_eq!(
        read(&mut stream, &[hidden_inter(), inter(3, 0x02)])
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn frames_past_the_sequence_s_largest_are_taken_only_when_asked_for() {
    // A key frame of 256x129 in the sequence of 256x128, then an inter frame of its size.
    let mut f = vec![(0, 1), (0, 2), (1, 1), (0, 1), (1, 1), (0, 3)];
    f.extend([(255, 8), (128, 8), (0, 1), (0, 1)]); // its size, render size, cdf
    f.extend(rest(false));
    let key = [sequence_header(), frame(f)];
    let mut f = vec![(0, 1), (1, 2), (1, 1), (0, 1), (0, 1), (1, 1), (1, 3)];
    f.extend([(7, 3), (1, 8), (0, 1)]); // primary_ref_frame, refresh_frame_flags, signaling
    f.extend([(0, 3); 7]);
    f.extend([(1, 1), (0, 1), (1, 1), (0, 1), (0, 1)]); // found_ref, mvs, filter, modes, cdf
    f.extend(rest(true));
    let inter = [frame(f)];

    let mut asked = Stream::new();
    asked.larger_frames = true;
    let mut plain = Stream::new();
    assert!(read(&mut plain, &key).is_err());
    let size = |frames: &[Frame]| {
        let size = &frames[0].header.size;
        [size.upscaled_width, size.frame_height, size.mi_rows]
    };
    assert_eq!(size(&read(&mut asked, &key).unwrap()), [256, 129, 34]);
    // A size taken from a reference frame is held to the same.
    asked.larger_frames = false;
    assert!(read(&mut asked, &inter).is_err());
    asked.larger_frames = true;
    assert_eq!(size(&read(&mut asked, &inter).unwrap()), [256, 129, 34]);
}
