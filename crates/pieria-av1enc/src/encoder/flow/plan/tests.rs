use super::{Plan, Step};
use crate::ec::tests::Lcg;
use crate::ec::tokens::Tokens;
use crate::ec::{Sink, SymbolWriter};
use crate::encoder::symbols::{self, Coder, Lane};
use crate::frame::TileRect;

/// Tiles of two columns and two rows: superblock rows 0 to 2 and 3 to 4, columns 0 to 1 and
/// 2 to 4.
fn rects() -> Vec<TileRect> {
    let rect = |(row_start, row_end), (col_start, col_end)| TileRect {
        row_start,
        row_end,
        col_start,
        col_end,
    };
    let across = [(0, 32), (32, 74)];
    [(0, 48), (48, 78)]
        .into_iter()
        .flat_map(|rows| across.map(|cols| rect(rows, cols)))
        .collect()
}

fn rows(rect: &TileRect) -> std::ops::Range<usize> {
    rect.row_start / 16..rect.row_end.div_ceil(16)
}

fn plan(rects: &[TileRect], filters: usize) -> Plan {
    let lane = |rect| {
        let coder = Coder {
            writer: SymbolWriter::new(true, usize::MAX),
            cdfs: Vec::new(),
        };
        Lane::new(rows(rect).len(), coder)
    };
    Plan::new(rects, rects.iter().map(lane).collect(), filters)
}

/// What the jobs done so far leave, as the jobs that read it see it.
#[derive(Default)]
struct Left {
    searched: Vec<(usize, usize, usize)>,
    tried: Vec<(usize, usize)>,
    found: Vec<(usize, usize)>,
    coded: Vec<usize>,
    filtered: Vec<usize>,
}

/// Checks that what `step` reads is there, with `out` the jobs still on their way: those a
/// job waits for itself may be among them.
fn check(step: &Step, rects: &[TileRect], left: &Left, out: &[Step]) {
    match *step {
        Step::Again(t, k) => {
            let columns = (rects[t].col_start..rects[t].col_end).step_by(16);
            for c in columns {
                assert!(left.searched.contains(&(t, k, c)), "{t} {k} {c}");
            }
            let before = |s: &Step| matches!(*s, Step::Again(u, j) if (u, j + 1) == (t, k));
            assert!(k == 0 || left.tried.contains(&(t, k - 1)) || out.iter().any(before));
        }
        Step::Write(symbols::Step::Find(t, k)) => {
            for j in 0..=k {
                assert!(left.tried.contains(&(t, j)), "row {k} found before {j}");
            }
        }
        Step::Filter(k) => {
            for (t, rect) in rects.iter().enumerate() {
                for row in rows(rect).filter(|row| row.abs_diff(k) <= 1) {
                    let row = row - rows(rect).start;
                    assert!(left.tried.contains(&(t, row)), "row {k} before {t} {row}");
                }
            }
        }
        _ => {}
    }
}

/// Tells `plan` that `step` is done, as a thread does.
fn finish(plan: &mut Plan, step: Step, left: &mut Left) {
    match step {
        Step::Search(t, k, c) => {
            plan.searched(t, k).unwrap();
            left.searched.push((t, k, c));
        }
        Step::Again(t, k) => {
            plan.tried(t, k).unwrap();
            left.tried.push((t, k));
        }
        Step::Write(symbols::Step::Find(t, k)) => {
            let mut tokens = Tokens::default();
            tokens.bool(true);
            plan.writing.found(t, k, tokens).unwrap();
            left.found.push((t, k));
        }
        Step::Write(symbols::Step::Code(t, coder, tokens)) => {
            plan.writing.coded(t, coder, tokens.len()).unwrap();
            left.coded.push(t);
        }
        Step::Filter(k) => left.filtered.push(k),
        _ => panic!("nothing to finish"),
    }
}

#[test]
fn every_job_comes_once_and_after_what_it_reads() {
    let rects = rects();
    for seed in 0..60 {
        let (mut rng, threads) = (Lcg(seed), 1 + seed as usize % 7);
        let filters = if seed % 3 == 0 { 0 } else { 5 };
        let mut plan = plan(&rects, filters);
        let (mut left, mut out) = (Left::default(), Vec::new());
        loop {
            let step = match out.len() < threads {
                true => plan.step(),
                false => Step::Wait,
            };
            match step {
                Step::Stop => break,
                Step::Wait => {
                    // Something is always on its way, or the work would never end.
                    let done = out.swap_remove(rng.below(out.len() as u32) as usize);
                    finish(&mut plan, done, &mut left);
                }
                step => {
                    check(&step, &rects, &left, &out);
                    out.push(step);
                }
            }
        }
        // Rows being filtered lead to no other job, so nobody waits for them.
        for step in out {
            assert!(matches!(step, Step::Filter(_)), "stopped with jobs to come");
            finish(&mut plan, step, &mut left);
        }
        let total = left.searched.len();
        left.searched.sort_unstable();
        left.searched.dedup();
        assert_eq!((total, left.searched.len()), (25, 25));
        for jobs in [&mut left.tried, &mut left.found] {
            jobs.sort_unstable();
            jobs.dedup();
            assert_eq!(jobs.len(), 10);
        }
        assert_eq!(left.coded.len(), 10);
        left.filtered.sort_unstable();
        assert_eq!(left.filtered, (0..filters).collect::<Vec<_>>());
        assert!(plan.lanes().is_some());
    }
}

#[test]
fn a_frame_that_fails_stops_every_thread_and_gives_no_tiles() {
    let mut plan = plan(&rects(), 5);
    assert!(matches!(plan.step(), Step::Search(0, 0, 0)));
    plan.fail();
    assert!(plan.more());
    assert!(matches!(plan.step(), Step::Stop));
    assert!(plan.lanes().is_none());
}

#[test]
fn a_frame_not_done_gives_no_tiles() {
    assert!(plan(&rects(), 5).lanes().is_none());
}

#[test]
fn a_thread_that_fails_after_the_last_job_is_handed_out_gives_no_tiles() {
    // Nobody waits for a row being filtered, so it can fail with every tile written.
    for fails in [false, true] {
        let mut plan = plan(&rects(), 5);
        let mut left = Left::default();
        loop {
            match plan.step() {
                Step::Stop => break,
                step => finish(&mut plan, step, &mut left),
            }
        }
        assert_eq!((left.coded.len(), left.filtered.len()), (10, 5));
        if fails {
            plan.fail();
        }
        assert_eq!(plan.lanes().is_none(), fails);
    }
}

#[test]
fn more_searches_are_the_next_in_order_and_fewer_as_they_run_out() {
    // 25 superblocks in all: with two threads, three more while 12 or more are left, then
    // as many as leave each thread two of its own.
    let rects = rects();
    let mut whole = plan(&rects, 0);
    let mut order = Vec::new();
    while let Step::Search(t, k, c) = whole.step() {
        order.push((t, k, c));
    }
    let mut some = plan(&rects, 0);
    let mut taken = Vec::new();
    let mut counts = Vec::new();
    while let Step::Search(t, k, c) = some.step() {
        taken.push((t, k, c));
        let more: [_; 3] = some.more_searches(2);
        counts.push(more.iter().flatten().count());
        // Those given are the first of the array, with none after a gap.
        assert!(more.iter().skip_while(|m| m.is_some()).all(Option::is_none));
        taken.extend(more.into_iter().flatten());
    }
    assert_eq!(taken, order);
    assert_eq!(order.len(), 25);
    assert_eq!(counts, [3, 3, 3, 3, 2, 1, 0, 0, 0, 0]);
    // With as many threads as superblocks, or none said, each takes one at a time.
    let mut each = plan(&rects, 0);
    assert!(matches!(each.step(), Step::Search(..)));
    assert_eq!(each.more_searches::<3>(25), [None; 3]);
    assert_eq!(each.more_searches::<3>(0).iter().flatten().count(), 3);
}
