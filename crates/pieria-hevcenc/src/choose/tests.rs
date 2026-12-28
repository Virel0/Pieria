use super::*;
use crate::cabac::Counter;
use crate::params::Kind;
use crate::syntax::residual::{Block, residual};
use crate::tables::contexts::initial;

/// A quantiser's scale and shift: a step is 65536 / 410, about 160.
const SCALE: (u32, u32) = (410, 16);

/// The next number of a linear congruential generator, 0 to 65535.
fn next(state: &mut u32) -> i32 {
    *state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
    (*state >> 16) as i32
}

/// Coefficients that fall off down and across, as a transform leaves them.
fn coefficients(log2: u32, state: &mut u32) -> Vec<i16> {
    let n = 1 << log2;
    let strength = 100 + next(state) % 1500;
    let of = |at: i32, state: &mut u32| {
        let most = strength * 4 / (4 + at % n + at / n);
        next(state) % (2 * most + 1) - most
    };
    (0..n * n)
        .map(|at| of(at, state))
        // What is left of small ones, as the forward transform leaves them.
        .map(|v| if v.abs() < 96 { 0 } else { v as i16 })
        .collect()
}

/// What `levels` cost for `block`: the squares they leave in 256ths of a step, and their bits.
fn cost(weigh: &Weigh<'_>, log2: u32, block: &[i16], levels: &[i16], hide: bool) -> f64 {
    let squares = block.iter().zip(levels).map(|(&c, &l)| {
        let step = f64::from(1 << SCALE.1) / f64::from(SCALE.0);
        let left = f64::from(c) / step - f64::from(l);
        left * left
    });
    let mut counter = Counter::new(*weigh.contexts);
    let any = levels.iter().any(|&l| l != 0);
    if any {
        let block = Block {
            levels,
            log2,
            chroma: weigh.chroma > 0,
            scan: weigh.scan,
            hide,
        };
        residual(&mut counter, &block);
    }
    let bits = counter.bits as f64 + weigh.bins(weigh.flag)[usize::from(any)] as f64;
    squares.sum::<f64>() + bits * weigh.price as f64 / f64::from(1 << POINT) / 65536.0
}

/// Each kind of block there is: its size, whether it is of chroma, and its scan.
fn kinds() -> Vec<(u32, usize, usize)> {
    let scans = |log2: u32| if log2 < 4 { 0..3 } else { 0..1 };
    let all = (2..=5).flat_map(|log2| scans(log2).map(move |scan| (log2, 0, scan)));
    let chroma = (2..=4).flat_map(|log2| scans(log2).map(move |scan| (log2, 1, scan)));
    all.chain(chroma).collect()
}

#[test]
fn chosen_levels_cost_less_than_the_nearest_and_than_a_dead_zone() {
    let contexts = initial(Kind::P, 30);
    let mut state = 7;
    for (log2, p, scan) in kinds() {
        let flag = if p > 0 {
            ctx::CBF_CHROMA
        } else {
            ctx::CBF_LUMA + 1
        };
        let weigh = Weigh::new(&contexts, (p, 0), scan, flag);
        let mut sums = [0.0; 3];
        for _ in 0..200 {
            let block = coefficients(log2, &mut state);
            let rounded = |add: i32| -> Vec<i16> {
                let of = |&c: &i16| {
                    let level = (i32::from(c.unsigned_abs()) * SCALE.0 as i32 + add) >> SCALE.1;
                    (level * i32::from(c.signum())) as i16
                };
                block.iter().map(of).collect()
            };
            let mut chosen = block.clone();
            let any = choose(weigh, log2, SCALE, &mut chosen);
            assert!(!any || chosen.iter().any(|&l| l != 0));
            if !any {
                chosen.fill(0);
            }
            let ways = [
                (&chosen, true),
                (&rounded(1 << 15), false),
                (&rounded((1 << 16) / 6), false),
            ];
            for (sum, (levels, hide)) in sums.iter_mut().zip(ways) {
                *sum += cost(&weigh, log2, &block, levels, hide);
            }
        }
        // By a fiftieth at the least, over them all.
        assert!(sums[0] < 0.98 * sums[1], "{log2} {p} {scan}: {sums:?}");
        assert!(sums[0] < 0.98 * sums[2], "{log2} {p} {scan}: {sums:?}");
    }
}

#[test]
fn the_parity_of_each_sub_block_is_its_first_sign() {
    let contexts = initial(Kind::I, 22);
    let (mut state, mut hidden) = (3, 0);
    for (log2, p, scan) in kinds() {
        let weigh = Weigh::new(&contexts, (p, 0), scan, ctx::CBF_LUMA);
        for _ in 0..200 {
            let mut block = coefficients(log2, &mut state);
            if !choose(weigh, log2, SCALE, &mut block) {
                continue;
            }
            for &[xs, ys] in sub_blocks(log2, scan) {
                let first = ((usize::from(ys) * 4) << log2) + usize::from(xs) * 4;
                let at = |[x, y]: [u8; 2]| block[first + (usize::from(y) << log2) + usize::from(x)];
                let levels = positions(scan).map(at);
                let there: Vec<usize> = (0..16).filter(|&n| levels[n] != 0).collect();
                let (Some(&a), Some(&b)) = (there.first(), there.last()) else {
                    continue;
                };
                if b - a >= APART {
                    let sum: i32 = levels.iter().map(|&l| i32::from(l)).sum();
                    assert_eq!(sum & 1 != 0, levels[a] < 0, "{levels:?}");
                    hidden += 1;
                }
            }
        }
    }
    assert!(hidden > 1000, "{hidden}");
}

#[test]
fn nothing_is_chosen_for_what_isnt_worth_its_bits() {
    let contexts = initial(Kind::P, 30);
    let weigh = Weigh::new(&contexts, (0, 0), 0, ctx::CBF_LUMA + 1);
    // One coefficient in a far corner, a little over half a step; and one of many steps.
    for (value, any) in [(100, false), (3000, true)] {
        let mut block = vec![0; 1024];
        block[32 * 29 + 30] = value;
        assert_eq!(choose(weigh, 5, SCALE, &mut block), any);
    }
}

/// A line of the largest coefficients at the finest quantiser: more than a residual leaves, whose
/// samples bound the squares of all its coefficients together.
#[test]
fn extremes_hold() {
    let contexts = initial(Kind::P, 0);
    for value in [i16::MAX, -i16::MAX] {
        let weigh = Weigh::new(&contexts, (1, 6), 0, ctx::CBF_CHROMA);
        let mut block = vec![0; 1024];
        block[..32].fill(value);
        assert!(choose(weigh, 5, (26_214, 16), &mut block));
        for &level in &block[..32] {
            assert!(level.abs_diff(value.signum() * 13_107) <= 1, "{level}");
        }
    }
}
