use super::*;
use crate::av1::sequence::blank;

fn header(refresh: u8, order_hint: u8) -> FrameHeader {
    FrameHeader {
        frame_type: FrameType::Inter,
        show_frame: false,
        showable_frame: true,
        refresh_frame_flags: refresh,
        order_hint,
        ref_valid: [true; NUM_REF_FRAMES],
        ..FrameHeader::default()
    }
}

#[test]
fn stores_frames_in_the_slots_they_refresh() {
    let seq = blank(0, false, false);
    let mut refs = Refs::default();
    let mut key = header(0xFF, 0);
    key.frame_type = FrameType::Key;
    refs.update(&key, &seq);
    assert!(
        refs.slots
            .iter()
            .all(|s| s.valid && s.frame_type == FrameType::Key)
    );
    refs.update(&header(0b0000_0110, 5), &seq);
    let hints: Vec<_> = refs.slots.iter().map(|s| s.order_hint).collect();
    assert_eq!(hints, [0, 5, 5, 0, 0, 0, 0, 0]);
    assert_eq!(refs.slot(1).frame_type, FrameType::Inter);
    assert!(refs.slot(2).showable_frame);
    assert_eq!(refs.prev_frame_id, None, "no frame IDs in the sequence");
}

#[test]
fn marks_slots_invalid_and_takes_sent_order_hints() {
    let seq = blank(0, false, false);
    let mut refs = Refs::default();
    let mut key = header(0xFF, 0);
    key.frame_type = FrameType::Key;
    refs.update(&key, &seq);
    let mut h = header(0b0000_0001, 3);
    h.ref_valid = [true, true, false, true, true, true, true, true];
    h.ref_order_hint = Some([3, 1, 2, 0, 0, 0, 0, 0]);
    refs.update(&h, &seq);
    assert!(refs.slot(0).valid && !refs.slot(2).valid);
    assert_eq!(refs.slot(0).order_hint, 3, "refreshed");
    assert_eq!((refs.slot(1).order_hint, refs.slot(2).order_hint), (1, 2));
}

#[test]
fn showing_a_key_frame_again_stores_it_everywhere_once() {
    let mut seq = blank(0, false, false);
    seq.frame_id_numbers_present = true;
    let mut refs = Refs::default();
    let mut hidden_key = header(0b0001_0000, 6);
    hidden_key.frame_type = FrameType::Key;
    hidden_key.current_frame_id = 9;
    refs.update(&hidden_key, &seq);
    assert_eq!(refs.prev_frame_id, Some(9));
    let mut other = header(0b0000_0001, 2);
    other.current_frame_id = 10;
    refs.update(&other, &seq);
    let shown = FrameHeader {
        show_existing_frame: true,
        frame_to_show_map_idx: 4,
        frame_type: FrameType::Key,
        refresh_frame_flags: 0xFF,
        ..FrameHeader::default()
    };
    refs.update(&shown, &seq);
    for slot in &refs.slots {
        assert_eq!(
            (slot.frame_type, slot.order_hint, slot.frame_id),
            (FrameType::Key, 6, 9)
        );
        assert!(slot.valid && !slot.showable_frame);
    }
    assert_eq!(refs.prev_frame_id, Some(9));

    // Showing an inter frame again changes nothing.
    let before = refs.clone();
    let again = FrameHeader {
        show_existing_frame: true,
        frame_type: FrameType::Inter,
        ..FrameHeader::default()
    };
    refs.update(&again, &seq);
    assert_eq!(refs, before);
}
