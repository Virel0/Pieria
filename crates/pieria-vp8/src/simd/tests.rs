//! Each kernel beside its twin, on whichever instructions the processor has.

use super::*;
use crate::craft::Rng;
use crate::tables::{SIX_TAPS, TWO_TAPS};

/// How often each kernel is tried.
const TRIES: usize = if cfg!(miri) { 25 } else { 4000 };

/// Samples of every sort: any, near each other, and at the ends of their range.
fn samples(rng: &mut Rng, len: usize) -> Vec<u8> {
    let kind = rng.below(4);
    let base = rng.below(256) as i32;
    (0..len)
        .map(|_| match kind {
            0 => rng.below(256) as u8,
            1 => (base + rng.below(9) as i32 - 4).clamp(0, 255) as u8,
            2 => (base + rng.below(41) as i32 - 20).clamp(0, 255) as u8,
            _ => (rng.below(2) * 255) as u8,
        })
        .collect()
}

#[test]
fn interpolation_is_the_twin_s() {
    let mut rng = Rng::new(1);
    for i in 0..TRIES {
        let src = samples(&mut rng, 32 * 24);
        let filters = if rng.percent(50) {
            &SIX_TAPS
        } else {
            &TWO_TAPS
        };
        let ways = [i & 1 != 0, i & 2 != 0];
        let part = [0; 2].map(|_| filters[rng.below(7) as usize + 1]);
        let size = [[4, 4], [8, 8], [16, 16], [8, 4], [16, 8]][i % 5];
        let at = [2 * 32 + 2 + rng.below(8) as usize, rng.below(4) as usize];
        let (mut vector, mut twin) = (vec![1; 20 * 16], vec![1; 20 * 16]);
        interpolate(block(&src, &mut vector, at, &part, size), ways);
        interpolate_twin(block(&src, &mut twin, at, &part, size), ways);
        assert_eq!(vector, twin, "{ways:?} {part:?} {size:?}");
        if size[0] > 8 {
            continue;
        }
        // The same block and another at once.
        let other = samples(&mut rng, 32 * 24);
        let (mut again, mut second, mut second_twin) =
            (vec![1; 20 * 16], vec![1; 20 * 16], vec![1; 20 * 16]);
        let two = [
            block(&src, &mut again, at, &part, size),
            block(&other, &mut second, at, &part, size),
        ];
        interpolate_two(two, ways);
        interpolate_twin(block(&other, &mut second_twin, at, &part, size), ways);
        assert_eq!(again, twin, "the first of two: {ways:?} {part:?} {size:?}");
        assert_eq!(second, second_twin, "{ways:?} {part:?} {size:?}");
    }
}

/// A block of lines 32 apart in `src` for lines 20 apart in `to`.
fn block<'a>(
    src: &'a [u8],
    to: &'a mut [u8],
    [at, to_at]: [usize; 2],
    [across, down]: &'a [[i16; 6]; 2],
    size: [usize; 2],
) -> Block<'a> {
    Block {
        src,
        at,
        stride: 32,
        across,
        down,
        to,
        to_at,
        to_stride: 20,
        size,
    }
}

/// Coefficients, some past what any stream should hold.
fn coefs(rng: &mut Rng) -> [i16; 16] {
    let most = [40, 2000, 65535][rng.below(3) as usize];
    let rate = rng.below(100);
    std::array::from_fn(|_| {
        let v = (rng.below(most) as i32 - most as i32 / 2) as i16;
        if rng.percent(rate) { v } else { 0 }
    })
}

#[test]
fn residue_is_the_twin_s() {
    let mut rng = Rng::new(2);
    for _ in 0..TRIES {
        let plane = samples(&mut rng, 20 * 6);
        let blocks = [coefs(&mut rng), coefs(&mut rng)];
        let firsts = coefs(&mut rng);
        let [a, b, c, d, ..] = firsts;
        let both = |vector: &dyn Fn(&mut [u8]), twin: &dyn Fn(&mut [u8])| {
            let (mut v, mut t) = (plane.clone(), plane.clone());
            vector(&mut v);
            twin(&mut t);
            assert_eq!(v, t, "{blocks:?} {firsts:?}");
        };
        both(&|p| add_two(&blocks, p, 21, 20), &|p| {
            add_two_twin(&blocks, p, 21, 20)
        });
        both(&|p| add_one(&blocks[0], p, 21, 20), &|p| {
            transform::add(&blocks[0], p, 21, 20);
        });
        both(&|p| add_firsts_4(&[a, b, c, d], p, 21, 20), &|p| {
            transform::add_firsts(&[a, b, c, d], p, 21, 20);
        });
        both(&|p| add_firsts_2(&[a, b], p, 21, 20), &|p| {
            transform::add_firsts(&[a, b], p, 21, 20);
        });
    }
}

#[test]
fn edges_are_filtered_as_the_twins_do() {
    let mut rng = Rng::new(3);
    let mut changed = 0;
    for _ in 0..TRIES {
        let planes = [0; 2].map(|_| samples(&mut rng, 24 * 24));
        let k = EdgeLimits {
            between_mbs: rng.percent(50),
            limit: rng.below(194) as u8,
            interior: rng.below(64) as u8,
            variance: rng.below(4) as u8,
        };
        let mut both = |vector: &dyn Fn([&mut [u8]; 2]), twin: &dyn Fn([&mut [u8]; 2])| {
            let (mut v, mut t) = (planes.clone(), planes.clone());
            vector(v.each_mut().map(|p| &mut p[..]));
            twin(t.each_mut().map(|p| &mut p[..]));
            assert_eq!(v, t, "{k:?}");
            changed += usize::from(v != planes);
        };
        let (at, s) = (4 * 24 + 4, 24);
        let (level, upright) = ((s, 1), (1, s));
        both(&|[a, _]| level_16(a, at, s, &k), &|[a, _]| {
            loopfilter::edge(a, at, level, 16, &k)
        });
        both(&|[a, _]| upright_16(a, at, s, &k), &|[a, _]| {
            loopfilter::edge(a, at, upright, 16, &k);
        });
        both(&|p| level_8(p, at, s, &k), &|p| {
            p.into_iter()
                .for_each(|p| loopfilter::edge(p, at, level, 8, &k));
        });
        both(&|p| upright_8(p, at, s, &k), &|p| {
            p.into_iter()
                .for_each(|p| loopfilter::edge(p, at, upright, 8, &k));
        });
        both(&|[a, _]| simple_level(a, at, s, k.limit), &|[a, _]| {
            loopfilter::simple_edge(a, at, level, k.limit);
        });
        both(&|[a, _]| simple_upright(a, at, s, k.limit), &|[a, _]| {
            loopfilter::simple_edge(a, at, upright, k.limit);
        });
    }
    assert!(changed > TRIES, "{changed} edges changed");
}
