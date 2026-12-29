use pieria_gpu::decode::{Codec, Stream};
use pieria_headers::nal::annex_b;

use super::*;
use crate::nvdec::h264::parameters;

#[test]
fn a_frame_inferred_for_a_gap_stays_the_picture_before_it() {
    let mut places = Places::new();
    assert_eq!(places.of(0), None);
    assert_eq!(places.decoded(0, 3), Some(0));
    // Two frames missing after slot 0's, the second standing for the first.
    places.stand_in(0, 1);
    places.stand_in(1, 2);
    assert_eq!([0, 1, 2].map(|s| places.of(s)), [Some(0); 3]);
    assert_eq!(places.decoded(1, 3), Some(1));
    // Slot 2 still needs surface 0, so slot 0's next picture goes elsewhere.
    assert_eq!(places.decoded(0, 3), Some(2));
    assert_eq!([0, 1, 2].map(|s| places.of(s)), [Some(2), Some(1), Some(0)]);
    // And slot 2's own is slot 0's now.
    assert_eq!(places.decoded(2, 3), Some(0));
    assert_eq!(places.of(17), None);
    assert_eq!(places.decoded(17, 3), None);
}

/// With one reference there are two slots. After a lost picture the next one is decoded into the slot
/// of the picture before the gap, which it refers to through the inferred frame's.
#[test]
fn a_picture_after_a_gap_does_not_overwrite_the_one_it_refers_to() {
    let mut places = Places::new();
    places.decoded(1, 2);
    places.stand_in(1, 0);
    assert_eq!(places.decoded(1, 2), Some(0));
    assert_eq!(places.of(0), Some(1));
}

#[test]
fn every_reference_after_a_lost_picture_has_a_surface() {
    let data = include_bytes!("../../../tests/files/h264-lost-176x144.h264");
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for nal in annex_b(data) {
        stream.push(nal, &mut steps).unwrap();
    }
    stream.finish(&mut steps);
    let (mut places, mut decoded, mut lost) = (Places::new(), 0, 0);
    for step in steps {
        match step {
            Step::Decode(job) => {
                let surface = places.decoded(job.slot, job.format.slots).unwrap();
                for r in &parameters(&job, &places).unwrap().dpb[..job.references.len()] {
                    assert_eq!(r.not_existing, 0);
                    assert_ne!(r.pic_idx, i32::from(surface));
                }
                decoded += 1;
            }
            Step::Conceal { from, to } => {
                places.stand_in(from, to);
                lost += 1;
            }
            Step::Output { slot, .. } => assert!(places.of(slot).is_some()),
        }
    }
    assert_eq!((decoded, lost), (11, 1));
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
