use super::*;

#[test]
fn an_answer_is_found_once_per_macroblock() {
    let seen = Seen::default();
    let asked = Cell::new(0);
    let find = |answer: Answer| {
        asked.set(asked.get() + 1);
        answer
    };
    let a = (7, 1, false);
    assert_eq!(
        seen.get(a, LEFT, || find(Some((6, 27, 8)))),
        Some((6, 27, 8))
    );
    assert_eq!(seen.get(a, LEFT, || find(None)), Some((6, 27, 8)));
    // None is kept too, and each slot apart.
    assert_eq!(seen.get(a, ABOVE, || find(None)), None);
    assert_eq!(seen.get(a, ABOVE, || find(Some((1, 2, 3)))), None);
    assert_eq!(asked.get(), 2);
    // Another macroblock, slice or kind asks afresh.
    for key in [(10, 1, false), (7, 2, false), (7, 1, true)] {
        assert_eq!(
            seen.get(key, LEFT, || find(Some((9, 1, 1)))),
            Some((9, 1, 1))
        );
    }
    assert_eq!(asked.get(), 5);
    // Forgetting makes the same macroblock ask again.
    seen.forget();
    assert_eq!(seen.get((7, 1, true), LEFT, || find(None)), None);
    assert_eq!(asked.get(), 6);
}

#[test]
fn answers_past_the_slots_or_too_large_to_keep_are_found_each_time() {
    let seen = Seen::default();
    let asked = Cell::new(0);
    let find = || {
        asked.set(asked.get() + 1);
        Some((usize::MAX, 0, 0))
    };
    for _ in 0..2 {
        assert_eq!(
            seen.get((0, 1, false), LEFT, find),
            Some((usize::MAX, 0, 0))
        );
        assert_eq!(
            seen.get((0, 1, false), SLOTS, find),
            Some((usize::MAX, 0, 0))
        );
    }
    assert_eq!(asked.get(), 4);
}

#[test]
fn a_wrapping_generation_clears_the_slots() {
    let seen = Seen::default();
    // Kept in generation 2, the first a macroblock starts.
    seen.get((0, 1, false), LEFT, || Some((5, 0, 0)));
    assert_eq!(seen.generation.get(), 2);
    // The count wraps after the largest and starts again at 1, then 2, where the slot must
    // have been cleared.
    seen.generation.set(u32::MAX);
    seen.get((1, 1, false), ABOVE, || None);
    assert_eq!(seen.generation.get(), 1);
    assert_eq!(
        seen.get((2, 1, false), LEFT, || Some((8, 0, 0))),
        Some((8, 0, 0))
    );
    assert_eq!(seen.generation.get(), 2);
}
