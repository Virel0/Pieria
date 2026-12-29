//! The categories, their sums and their offsets against the specification's words, and the
//! syntax against the bits it says.

use super::*;
use crate::params::Kind;
use crate::tables::contexts::initial;

/// A picture of 10 bits, `WIDE` across, with a sample before each line's first.
const WIDE: usize = 70;
const HIGH: usize = 9;

fn picture(seed: u32) -> Vec<Vec<u16>> {
    let mut s = seed;
    let mut next = || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        // Few values, so that neighbours are often alike, and the range's ends.
        [0, 1, 2, 3, 500, 501, 1022, 1023][(s >> 29) as usize]
    };
    (0..HIGH)
        .map(|_| (0..WIDE + 1).map(|_| next()).collect())
        .collect()
}

/// The category of sample (`x`, `y`) by 8-411 and 8-412, less one; none for `edgeIdx` 0.
fn category(picture: &[Vec<u16>], [x, y]: [usize; 2], class: usize) -> Option<usize> {
    let ([hx, vx], [hy, vy]) = [
        ([-1, 1], [0, 0]),
        ([0, 0], [-1, 1]),
        ([-1, 1], [-1, 1]),
        ([1, -1], [-1, 1]),
    ][class];
    let sample = |dx: i32, dy: i32| {
        let (x, y) = (x as i32 + dx, y as i32 + dy);
        let there = (0..WIDE as i32).contains(&x) && (0..HIGH as i32).contains(&y);
        there.then(|| i32::from(picture[y as usize][x as usize + 1]))
    };
    let here = sample(0, 0)?;
    let index = 2 + (here - sample(hx, hy)?).signum() + (here - sample(vx, vy)?).signum();
    [Some(0), Some(1), None, Some(2), Some(3)][index as usize]
}

#[test]
fn samples_are_sorted_and_offset_as_the_specification_has_it() {
    for seed in 0..40 {
        let (rec, source) = (picture(seed), picture(seed + 100));
        let source: Vec<&[u16]> = source.iter().map(|l| &l[1..]).collect();
        let by = [31, 7, -3, -31];
        for (from, to) in [(0, 64), (64, WIDE), (8, 9)] {
            let reach = Reach {
                from,
                to,
                wide: WIDE,
            };
            let mut sums = Sums::default();
            let mut expected = Sums::default();
            for y in 0..HIGH {
                let line = |y: Option<usize>| y.and_then(|y| rec.get(y)).map_or(&[][..], |l| l);
                let around = [line(y.checked_sub(1)), line(Some(y)), line(Some(y + 1))];
                lines::sum(&mut sums, source[y], around, reach);
                for (class, expected) in expected.iter_mut().enumerate() {
                    let mut out = rec[y][1..].to_vec();
                    let mut wanted = out.clone();
                    let plan = Plan {
                        class: Some(class as u8),
                        by,
                    };
                    lines::add(plan, around, reach, 10, &mut out[..to]);
                    for x in from..to {
                        if let Some(k) = category(&rec, [x, y], class) {
                            let v = i32::from(rec[y][x + 1]);
                            wanted[x] = (v + i32::from(by[k])).clamp(0, 1023) as u16;
                            let sum = &mut expected[k];
                            sum.count += 1;
                            sum.above += i32::from(source[y][x]) - v;
                        }
                    }
                    assert_eq!(out, wanted, "line {y}, class {class}, from {from}");
                }
            }
            assert_eq!(sums, expected, "from {from}");
        }
    }
}

#[test]
fn an_offset_is_as_large_as_its_bits_are_worth() {
    let sum = |count, above| Sum { count, above };
    let price = |bit| Price { bit, most: 7 };
    // Ten samples 3 too low on average: 3 saves 90, 2 80 and 1 50.
    assert_eq!(price(0).best(sum(10, 30), true).0, 3);
    assert_eq!(price(20 << 8).best(sum(10, 30), true).0, 2);
    assert_eq!(price(60 << 8).best(sum(10, 30), true).0, 0);
    // No larger than the syntax has them, and only of the category's sign.
    assert_eq!(price(0).best(sum(10, 300), true).0, 7);
    assert_eq!(price(0).best(sum(10, 300), false).0, 0);
    assert_eq!(price(0).best(sum(10, -30), false).0, -3);
    assert_eq!(price(1).best(sum(0, 0), true), (0, 1));
}

#[test]
fn chroma_planes_share_their_line_but_not_their_offsets() {
    let mut sums = [Sums::default(); 2];
    let some = |above| Sum { count: 100, above };
    // The line across suits Cb a little better, the line down Cr much better.
    sums[0][0][0] = some(300);
    sums[0][1][0] = some(200);
    sums[1][1][3] = some(-500);
    let [cb, cr] = &sums;
    let plans = Price { bit: 256, most: 7 }.plans([cb, cr], [0; 2]);
    assert_eq!(plans.map(|p| p.class), [Some(1); 2]);
    assert_eq!(plans.map(|p| p.by), [[2, 0, 0, 0], [0, 0, 0, -5]]);
}

#[test]
fn a_merged_block_says_no_more_than_that() {
    let own = [Plan {
        class: Some(2),
        by: [1, 0, 0, -7],
    }; 3];
    let bits = |near: &Near, source| {
        let mut counter = Counter::new(initial(Kind::P, 30));
        write(&mut counter, near, source, &own, 8);
        counter.contexts = initial(Kind::P, 30);
        counter.bits
    };
    let both = [Some(own); 2];
    assert!(bits(&both, Source::Left) < bits(&both, Source::Above));
    assert!(bits(&both, Source::Above) < 4 * BIT);
    // Three planes' offsets of 2, 1, 1 and 7 bits, and what else is of even chances.
    let alone = bits(&[None; 2], Source::Own);
    assert!(alone > (33 + 2 + 4) * BIT && alone < (33 + 2 + 4 + 4) * BIT);
}
