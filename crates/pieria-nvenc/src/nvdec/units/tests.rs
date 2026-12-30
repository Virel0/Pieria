use pieria_gpu::decode::{Codec, Stream};
use pieria_headers::nal::annex_b;

use super::*;
use crate::nvdec::h264::parameters;

#[test]
fn a_slot_holds_a_picture_once_one_is_decoded_there() {
    let mut places = Places::new();
    assert_eq!(places.of(1), None);
    assert_eq!(places.decoded(1, 3), Some(1));
    assert_eq!([0, 1, 2].map(|s| places.of(s)), [None, Some(1), None]);
    // The decoder has three surfaces.
    assert_eq!(places.decoded(3, 3), None);
    assert_eq!((places.of(3), places.of(17)), (None, None));
    assert_eq!(places.decoded(17, 3), None);
}

/// NVDEC failed a picture whose stored frames named one surface several times.
#[test]
fn every_reference_after_lost_pictures_has_a_surface_of_its_own() {
    let several = include_bytes!("../../../../pieria-vaapi/tests/files/h264-gaps-176x144.h264");
    let one = include_bytes!("../../../tests/files/h264-lost-176x144.h264");
    for (data, pictures) in [(&several[..], (9, 3)), (&one[..], (11, 1))] {
        let mut stream = Stream::new(&Limits::default());
        let mut steps = Vec::new();
        for nal in annex_b(data) {
            stream.push(nal, &mut steps).unwrap();
        }
        stream.finish(&mut steps);
        let (mut places, mut inferred, mut counts) = (Places::new(), Vec::new(), (0, 0));
        for step in steps {
            match step {
                Step::Decode(job) => {
                    let slots = job.format.slots;
                    for (from, to) in inferred.drain(..) {
                        assert!(from != to && places.of(from).is_some());
                        assert!(job.repeating(from, &places).is_ok());
                        assert_eq!(places.decoded(to, slots), Some(to));
                        counts.1 += 1;
                    }
                    let p = parameters(&job, &places).unwrap();
                    let used = &p.dpb[..job.references.len()];
                    let mut surfaces: Vec<i32> = used.iter().map(|r| r.pic_idx).collect();
                    surfaces.push(i32::from(job.slot));
                    surfaces.sort_unstable();
                    surfaces.dedup();
                    assert_eq!(surfaces.len(), used.len() + 1);
                    assert!(used.iter().all(|r| r.not_existing == 0));
                    assert_eq!(places.decoded(job.slot, slots), Some(job.slot));
                    counts.0 += 1;
                }
                Step::Conceal { from, to } => inferred.push((from, to)),
                Step::Output { slot, .. } => assert!(places.of(slot).is_some()),
            }
        }
        assert_eq!(counts, pictures);
    }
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
