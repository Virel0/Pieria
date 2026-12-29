//! The parts of a file that its index lists, and what lies between them.

/// Adds the stretch from `at` to `end` to `runs`, as part of the last where it follows it.
pub(super) fn add(runs: &mut Vec<(u64, u64)>, at: u64, end: u64) {
    match runs.last_mut() {
        Some(last) if last.1 == at => last.1 = end,
        _ => runs.push((at, end)),
    }
}

/// What of each of `areas`, which follow one another, none of `runs` covers.
pub(super) fn gaps(areas: &[(u64, u64)], mut runs: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    runs.sort_unstable();
    let mut runs = runs.into_iter().peekable();
    let mut out = Vec::new();
    // Where the runs so far reach, which may be into a later area.
    let mut reach = 0;
    for &(start, end) in areas {
        let mut at = reach.max(start);
        while let Some((from, to)) = runs.next_if(|r| r.0 < end) {
            if from > at {
                out.push((at, from));
            }
            reach = reach.max(to);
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
        let areas = [(0, 10), (10, 20), (30, 40), (50, 60)];
        assert_eq!(
            gaps(&areas, vec![(5, 35), (6, 7)]),
            [(0, 5), (35, 40), (50, 60)]
        );
    }

    /// Going through every run for each area would take hours.
    #[test]
    fn many_areas_and_runs_are_gone_through_once() {
        let areas: Vec<_> = (0..1_000_000).map(|i| (i * 10, i * 10 + 8)).collect();
        let runs = areas.iter().map(|a| (a.0, a.1 - 1)).collect();
        assert_eq!(gaps(&areas, runs).len(), 1_000_000);
    }
}
