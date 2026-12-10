#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

#[test]
fn frames_whose_times_never_come_fail_the_copy_rather_than_pile_up() {
    let mut held = Held {
        frames: VecDeque::new(),
        times: DecodeTimes::at_file_start(2, 1, 1),
        scale: 1,
        skip_before: None,
    };
    let mut out = Vec::new();
    let mut each = |p: Packet| {
        out.push(p);
        Ok(ControlFlow::Continue(()))
    };
    for decode in 0..=MOST_HELD as u64 {
        held.frames.push_back(Waiting {
            decode,
            pts: None,
            keyframe: false,
            data: Vec::new(),
        });
        let r = held.send(Vec::new(), &mut each);
        assert_eq!(r.is_err(), decode == MOST_HELD as u64);
    }
    assert!(out.is_empty());
}
