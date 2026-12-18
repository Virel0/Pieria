//! Times read by place ([`Presented::by_place`]), as VC-1's pictures through NVDEC are timed.

use pieria_core::Limits;
use pieria_nvenc::nvdec::{Av1Decoder, Vc1Decoder};

use super::*;
use crate::gpu_decode::decoder::Decoder;

/// Frames decoded I P B B P B B, 40 ms apart, as a container stores their decoding times...
const DECODING: [i64; 7] = [0, 40, 80, 120, 160, 200, 240];
/// ...and as one stores their presentation times: each anchor after its B pictures.
const PRESENTATION: [i64; 7] = [0, 120, 40, 80, 240, 160, 200];

#[test]
fn a_place_takes_its_time_from_either_kind_of_timestamp() {
    for stored in [DECODING, PRESENTATION] {
        let mut p = Presented::new((1, 1_000));
        p.by_place();
        // The decoder puts a picture out once the frames up to its place and one more are
        // read: place n is asked for with n + 2 frames read at most.
        let mut got = Vec::new();
        for (n, &time) in stored.iter().enumerate() {
            p.read(time);
            if let Some(place) = n.checked_sub(1) {
                got.push(p.pts(place as u64).unwrap());
            }
        }
        got.push(p.pts(6).unwrap());
        assert_eq!(got, DECODING, "{stored:?}");
    }
}

#[test]
fn without_places_a_tag_is_its_own_frames_time() {
    let mut p = Presented::new((1, 1_000));
    for time in PRESENTATION {
        p.read(time);
    }
    assert_eq!(p.pts(1), Some(120));
    p.by_place();
    assert_eq!(p.pts(1), Some(40));
    assert_eq!(p.pts(7), None);
}

#[test]
fn burn_in_times_follow_places_too() {
    let mut p = Presented::new((1, 1_000));
    p.by_place();
    for time in PRESENTATION {
        p.read(time);
    }
    // Places 2 and 3, from the first picture's time on: 80 and 120 ms after place 0.
    assert_eq!(p.of(Some(0)).unwrap(), 0);
    assert_eq!(p.of(Some(2)).unwrap(), 80_000_000);
    assert_eq!(p.of(Some(3)).unwrap(), 120_000_000);
    // A place holds one picture.
    assert!(p.of(Some(3)).is_err());
}

#[test]
fn only_nvdecs_vc1_pictures_are_tagged_by_place() {
    let limits = Limits::default();
    // Opened only when a picture comes: no GPU is touched here.
    let mut vc1 = Decoder::NvVc1(Box::new(Vc1Decoder::new(0, &limits)));
    assert!(vc1.tag_by_place());
    let vulkan = std::cell::OnceCell::new();
    let hosted = crate::gpu_decode::hosted::Hosted::new(vc1, &vulkan, &limits);
    assert!(Decoder::Hosted(Box::new(hosted)).tag_by_place());
    let mut av1 = Decoder::Nvdec(Box::new(Av1Decoder::new(0, &limits)));
    assert!(!av1.tag_by_place());
}
