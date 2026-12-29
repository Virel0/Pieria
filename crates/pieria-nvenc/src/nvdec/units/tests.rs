use pieria_gpu::decode::Codec;

use super::*;

#[test]
fn a_frame_inferred_for_a_gap_is_the_picture_before_it_while_that_lasts() {
    let mut places = Places::new();
    assert_eq!(places.of(0), None);
    places.decoded(0);
    // Two frames missing after slot 0's, the second standing for the first.
    places.stand_in(0, 1);
    places.stand_in(1, 2);
    assert_eq!([0, 1, 2].map(|s| places.of(s)), [Some(0); 3]);
    // One's slot is decoded into: the other still stands.
    places.decoded(1);
    assert_eq!([0, 1, 2].map(|s| places.of(s)), [Some(0), Some(1), Some(0)]);
    // The surface they stood on is: nothing stands for them.
    places.decoded(0);
    assert_eq!([0, 1, 2].map(|s| places.of(s)), [Some(0), Some(1), None]);
    assert_eq!(places.of(17), None);
}

#[test]
fn a_decoder_takes_only_the_size_and_window_it_was_opened_for() {
    let open = Format {
        codec: Codec::H264,
        profile_idc: 100,
        level_idc: 41,
        bit_depth: 8,
        coded_extent: [1920, 1088],
        crop: [0, 0, 1920, 1080],
        interlaced: false,
        slots: 5,
        references: 4,
    };
    let fewer = Format { slots: 3, ..open };
    let more = Format { slots: 6, ..open };
    let deeper = Format {
        bit_depth: 10,
        ..open
    };
    let smaller = Format {
        coded_extent: [1280, 720],
        crop: [0, 0, 1280, 720],
        ..open
    };
    let window = Format {
        crop: [0, 0, 1920, 1088],
        ..open
    };
    let taken = [open, fewer, more, deeper, smaller, window].map(|next| fits(&open, &next));
    assert_eq!(taken, [true, true, false, false, false, false]);
}
