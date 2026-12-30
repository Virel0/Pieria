use pieria_headers::vc1;

use super::types::advanced_picture;
use super::*;

/// A picture of MPEG-2 of the coding type `kind`.
fn picture(kind: u8) -> Vec<u8> {
    vec![0, 0, 1, 0, 0, kind << 3, 0, 0]
}

/// The order of an MPEG-2 stream, delayed or not, read from the file's start or not.
fn order(delayed: bool, from_start: bool) -> ShownOrder {
    ShownOrder {
        rule: Rule::Types(Types::new(Typed::Mpeg2, delayed, from_start)),
        setup: Vec::new(),
        lengths: None,
        packed: None,
        times: Vec::new(),
        base: 0,
        held: VecDeque::new(),
        origins: VecDeque::new(),
    }
}

/// When pictures of the types `kinds`, stored 40 ms apart, are shown, in decode order.
fn times(mut order: ShownOrder, kinds: &[u8]) -> Vec<i64> {
    let mut out = Vec::new();
    for (n, &kind) in kinds.iter().enumerate() {
        out.extend(order.push(Frame {
            stream: 0,
            time: n as i64 * 40,
            keyframe: kind == 1,
            offset: 0,
            data: picture(kind),
        }));
    }
    out.extend(order.finish());
    assert_eq!(out.len(), kinds.len());
    let decoded: Vec<i64> = out.iter().map(|s| s.frame.time).collect();
    assert!(decoded.is_sorted());
    out.iter().map(|s| s.time).collect()
}

#[test]
fn pictures_are_shown_by_their_types() {
    let kinds = [1, 2, 3, 3, 2, 2];
    assert_eq!(
        times(order(true, true), &kinds),
        [0, 160, 80, 120, 200, 240]
    );
    // Read from further on, the first is no different from others.
    assert_eq!(times(order(true, false), &kinds)[0], 40);
}

#[test]
fn a_b_picture_delays_the_ones_after_it_whatever_the_stream_says() {
    let kinds = [1, 2, 2, 3, 2, 2];
    assert_eq!(
        times(order(false, true), &kinds),
        [0, 40, 160, 120, 200, 240]
    );
    assert_eq!(times(order(false, true), &[1, 2, 2]), [0, 40, 80]);
}

#[test]
fn no_run_of_b_pictures_holds_more_than_the_most() {
    let kinds: Vec<u8> = [1, 2].into_iter().chain([3; 500]).collect();
    let mut order = order(true, true);
    for (n, &kind) in kinds.iter().enumerate() {
        order.push(Frame {
            stream: 0,
            time: n as i64,
            keyframe: false,
            offset: 0,
            data: picture(kind),
        });
        assert!(order.held.len() <= MOST_HELD);
        assert!(order.times.len() <= 2 * TIMES_KEPT);
    }
}

#[test]
fn an_advanced_profile_picture_is_found_with_a_start_code_or_without() {
    assert_eq!(advanced_picture(&[0xAD, 1, 2]), [0xAD, 1, 2]);
    let after = [0, 0, 1, vc1::ENTRY_POINT, 9, 0, 0, 1, vc1::FRAME, 0xAD, 1];
    assert_eq!(advanced_picture(&after), [0xAD, 1]);
    assert_eq!(advanced_picture(&[0, 0, 1, 9]), [0u8; 0]);
}
