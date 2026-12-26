use super::*;
use crate::transcode::units::Sample;

/// Pictures shown at `times`, in coding order.
fn pictures(times: &[i64]) -> Vec<Picture> {
    let one = |&ns: &i64| Picture {
        ns,
        sample: Sample {
            data: Vec::new(),
            keyframe: false,
        },
    };
    times.iter().map(one).collect()
}

#[test]
fn pictures_in_the_order_shown_are_decoded_then() {
    let shown = [3, 5, 5, 4];
    assert_eq!(ahead(&pictures(&shown), 0, Some(9)), shown);
    assert!(ahead(&[], 2, None).is_empty());
}

#[test]
fn each_is_decoded_as_many_pictures_sooner_as_a_decoder_holds_back() {
    let pictures = pictures(&[100, 140, 120, 110, 130, 150]);
    assert_eq!(self::shown(&pictures), [100, 110, 120, 130, 140, 150]);
    let decoded = ahead(&pictures, 2, None);
    assert_eq!(decoded, [80, 90, 100, 110, 120, 130]);
    assert!(pictures.iter().zip(&decoded).all(|(p, &d)| d <= p.ns));
    // As after the segment before, whose last picture was decoded two pictures sooner too.
    assert_eq!(ahead(&pictures, 2, Some(70)), decoded);
}

#[test]
fn uneven_pictures_are_never_decoded_out_of_turn() {
    let late = pictures(&[1_000, 1_900, 1_600]);
    assert_eq!(ahead(&late, 2, Some(970)), [980, 990, 1_000]);
    assert_eq!(ahead(&late, 2, None), [400, 700, 1_000]);
    // One alone, and ones seconds apart: within what MPEG-TS puts before the first.
    let first = |times: &[i64]| ahead(&pictures(times), 2, None)[0];
    assert_eq!(first(&[0]), -2 * ALONE_NS);
    assert_eq!(first(&[0, 9_000_000_000]), -1_000_000_000);
}
