use super::*;
use crate::boolean::BoolDecoder;
use crate::craft::{Plan, Rng, Taste, Writer};

/// The header `plan` writes, read with `state`.
fn read(plan: &Plan, state: &mut State) -> Header {
    let mut writer = Writer::new(Rng::new(1), Taste::default());
    plan.write(&mut writer);
    let data = writer.finish();
    let mut bits = BoolDecoder::new(&data);
    Header::read(&mut bits, plan.key, plan.version, state)
}

#[test]
fn the_steps_are_those_measured() {
    // Indices, and the steps of the first and the other coefficients of each kind of block
    // (docs/observations/vp8.md).
    for (index, y, y2, uv) in [
        (0, [4, 4], [8, 8], [4, 4]),
        (3, [7, 7], [14, 10], [7, 7]),
        (58, [53, 66], [106, 102], [53, 66]),
        (117, [132, 234], [264, 362], [132, 234]),
        (118, [134, 239], [268, 370], [132, 239]),
        (127, [157, 284], [314, 440], [132, 284]),
    ] {
        assert_eq!(steps(index, [0; 5]), Steps { y, y2, uv }, "index {index}");
    }
    // Each delta changes one step, and no index goes past the tables.
    let changed = steps(120, [15, -15, 15, -15, -1]);
    assert_eq!(changed.y, [157, 249]);
    assert_eq!(changed.y2, [2 * 106, 440]);
    assert_eq!(changed.uv, [106, 245]);
}

#[test]
fn what_a_frame_says_of_segments_and_levels_holds_until_the_next_key_frame() {
    let mut state = State::default();
    let mut plan = Plan::key([16, 16]);
    plan.quantizer = 50;
    plan.segments = Some((
        Some([Some(10), None, Some(30)]),
        Some((
            false,
            [Some(-60), None, Some(90), Some(5)],
            [Some(20), Some(-63), None, None],
        )),
    ));
    plan.by_mode = Some(Some([
        Some(2),
        None,
        Some(-2),
        None,
        Some(4),
        Some(-12),
        Some(2),
        Some(12),
    ]));
    let key = read(&plan, &mut state);
    assert_eq!(key.segment_probs, Some([10, 255, 30]));
    // The luma's steps at the indices 0 (held), 50, 127 (held) and 55.
    assert_eq!(key.steps.map(|s| s.y[1]), [4, 54, 284, 60]);
    // Levels: the frame's and the segment's, then by reference frame and mode, held each time.
    let level = |h: &Header, s, r, m| h.adjust.level(10, s, r, m);
    assert_eq!(level(&key, 0, 0, None), 32);
    assert_eq!(level(&key, 0, 0, Some(0)), 36);
    assert_eq!(level(&key, 1, 2, None), 0);
    assert_eq!(level(&key, 2, 2, Some(1)), 0);
    assert_eq!(level(&key, 3, 1, Some(3)), 22);
    // A frame that says nothing keeps it all, and one without segments leaves it for later.
    let mut inter = Plan::inter();
    inter.quantizer = 50;
    assert_eq!(level(&read(&inter, &mut state), 0, 0, None), 10);
    inter.segments = Some((None, None));
    inter.by_mode = Some(None);
    let later = read(&inter, &mut state);
    assert_eq!(later.segment_probs, None);
    assert_eq!(later.steps, key.steps);
    assert_eq!(level(&later, 0, 0, Some(0)), 36);
    // The next key frame starts afresh.
    let mut plan = Plan::key([16, 16]);
    plan.segments = Some((None, None));
    plan.by_mode = Some(None);
    let fresh = read(&plan, &mut state);
    assert_eq!(level(&fresh, 0, 0, Some(0)), 10);
    assert_eq!(fresh.steps[0], fresh.steps[2]);
}

#[test]
fn probabilities_changed_for_one_frame_are_put_back() {
    let mut state = State::default();
    let mut plan = Plan::key([16, 16]);
    (plan.coef_changes, plan.keep_probs) = (300, false);
    let once = read(&plan, &mut state);
    assert_ne!(once.probs.coef, DEFAULT_COEF_PROBS);
    assert_eq!(state.probs.coef, DEFAULT_COEF_PROBS);
    let mut plan = Plan::inter();
    (plan.coef_changes, plan.mv_changes) = (300, 300);
    plan.y_probs = Some([1, 2, 3, 4]);
    let kept = read(&plan, &mut state);
    assert_eq!(state.probs.coef, kept.probs.coef);
    assert_eq!(state.probs.mv, kept.probs.mv);
    assert_ne!(kept.probs.mv, DEFAULT_MV_PROBS);
    assert_eq!(read(&Plan::inter(), &mut state).probs.y, [1, 2, 3, 4]);
    let key = read(&Plan::key([16, 16]), &mut state);
    assert_eq!(key.probs.coef, DEFAULT_COEF_PROBS);
    assert_eq!(key.probs.y, DEFAULT_Y_PROBS);
}
