use super::*;
use crate::encoder::exponents::shape;
use crate::exponents::{channel_groups, group_size};

/// The cost the planner counts for a plan, worked out from its exponents.
fn cost(raw: &[[u8; BINS]; BLOCKS], end: usize, plan: &Plan) -> u32 {
    let mut total = 0;
    for ((block, &strategy), exponents) in raw.iter().zip(&plan.strategy).zip(&plan.exponents) {
        if strategy != 0 {
            let groups = channel_groups(end, group_size(strategy).unwrap());
            total += 4 + 7 * groups as u32 + 8;
        }
        for (r, e) in block.iter().zip(exponents).take(end) {
            assert!(e <= r);
            total += u32::from(r - e);
        }
    }
    total
}

#[test]
fn finds_the_cheapest_plan() {
    let end = 133;
    let mut raw = [[0u8; BINS]; BLOCKS];
    for (b, block) in raw.iter_mut().enumerate() {
        for (i, e) in block.iter_mut().enumerate() {
            // Blocks 0 to 2 alike, 3 louder, 4 and 5 alike again.
            let base = if b == 3 { 2 } else { 8 };
            *e = (base + (i / 9 + b / 4) % 5) as u8;
        }
    }
    let mut out = Plan::default();
    plan(&raw, end, false, Choice::Any, &mut out);
    let best = cost(&raw, end, &out);
    assert_ne!(out.strategy[0], 0);
    // Every way of cutting the blocks into runs, with every strategy for each run, costs as
    // much or more.
    for cuts in 0u32..32 {
        for strategies in 0u32..729 {
            let mut other = Plan::default();
            let mut s = strategies;
            let mut start = 0;
            for stop in 1..=BLOCKS {
                if stop < BLOCKS && cuts >> (stop - 1) & 1 == 0 {
                    continue;
                }
                let strategy = (s % 3 + 1) as u8;
                s /= 3;
                let mut shared = [24u8; BINS];
                for block in &raw[start..stop] {
                    for (x, &e) in shared.iter_mut().zip(block) {
                        *x = (*x).min(e);
                    }
                }
                let mut shaped = [0u8; BINS];
                shape(&shared, end, strategy, false, &mut shaped);
                for b in start..stop {
                    other.strategy[b] = if b == start { strategy } else { 0 };
                    other.exponents[b] = shaped;
                }
                start = stop;
            }
            assert!(cost(&raw, end, &other) >= best);
        }
    }
}

#[test]
fn cheapest_sends_one_coarse_set() {
    let raw = [[5u8; BINS]; BLOCKS];
    let mut out = Plan::default();
    plan(&raw, 79, false, Choice::Cheapest, &mut out);
    assert_eq!(out.strategy, [3, 0, 0, 0, 0, 0]);
    let mut lfe = Plan::default();
    plan(&raw, 7, true, Choice::Any, &mut lfe);
    assert_eq!(lfe.strategy, [1, 0, 0, 0, 0, 0]);
    assert_eq!(lfe.groups[0], 2);
}
