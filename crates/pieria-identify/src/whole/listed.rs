//! The parts of a file that its index lists, and what lies between them.

/// Adds the stretch from `at` to `end` to `runs`, as part of the last where it follows it.
pub(super) fn add(runs: &mut Vec<(u64, u64)>, at: u64, end: u64) {
    match runs.last_mut() {
        Some(last) if last.1 == at => last.1 = end,
        _ => runs.push((at, end)),
    }
}

/// What of each of `areas` none of `runs` covers.
pub(super) fn gaps(areas: &[(u64, u64)], mut runs: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    runs.sort_unstable();
    let mut out = Vec::new();
    for &(start, end) in areas {
        let mut at = start;
        // Those that end before the area starts can't cover any of it, but one that starts
        // before may: overlapping ones aren't in the order of their ends.
        for &(from, to) in runs.iter().take_while(|r| r.0 < end) {
            if from > at {
                out.push((at, from));
            }
            at = at.max(to);
        }
        if at < end {
            out.push((at, end));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_are_what_no_run_covers() {
        let mut runs = Vec::new();
        for (at, end) in [(10, 20), (20, 30), (50, 60), (55, 58), (5, 12)] {
            add(&mut runs, at, end);
        }
        assert_eq!(runs, [(10, 30), (50, 60), (55, 58), (5, 12)]);
        let found = gaps(&[(0, 40), (52, 70), (80, 90)], runs);
        assert_eq!(found, [(0, 5), (30, 40), (60, 70), (80, 90)]);
        assert_eq!(gaps(&[(0, 9)], Vec::new()), [(0, 9)]);
        assert_eq!(gaps(&[], vec![(0, 9)]), []);
    }
}
