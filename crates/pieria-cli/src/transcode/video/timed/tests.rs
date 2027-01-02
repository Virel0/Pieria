use super::*;

const S: i64 = 1_000_000_000;

#[test]
fn what_is_done_before_pictures_are_placed_goes_by_the_times_they_are_placed_at() {
    let clocked = || Timed {
        recent: Some(VecDeque::new()),
        latest: None,
        given: 0,
        step: 0,
        behind: 0,
        refused: None,
    };
    // The fourth comes out late, and the last five so late that the clock started again.
    let stored = [0, 40, 80, 60, 120, 10, 11, 12, 13, 14].map(|ms| ms * S / 1000);
    let times = placed(clocked(), move |tag| stored.get(tag as usize).copied());
    let times: Vec<_> = (0..10).map(|tag| times(Some(tag))).collect();
    assert_eq!(times.get(3), Some(&Some(S / 10)));
    let mut sink = clocked();
    for (ns, time) in stored.into_iter().zip(times) {
        assert_eq!(time, Some(sink.rising(ns).unwrap_or(ns)));
    }
    assert!(sink.refused().is_some());
}
