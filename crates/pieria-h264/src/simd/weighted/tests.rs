use super::*;
use crate::weights;

/// Numbers to test with.
fn noise(seed: u32) -> impl FnMut() -> u32 {
    let mut s = seed;
    move || {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s
    }
}

/// Weights as the syntax gives them (8 bits, `logWD` to 7, offsets of 8 bits), or now and then
/// as far as a [`Mix`] goes.
fn weight(next: &mut impl FnMut() -> u32) -> Weight {
    let wide = next().is_multiple_of(6);
    let mut number = |narrow: i32, most: i32| {
        let span = if wide { most } else { narrow };
        match next() % 10 {
            0 => span - 1,
            1 => -span,
            _ => (next() % (2 * span as u32)) as i32 - span,
        }
    };
    Weight {
        w: [number(128, 32768), number(128, 32768)],
        o: [number(128, MOST_OFFSET), number(128, MOST_OFFSET)],
        log_wd: next() % if wide { MOST_LOG_WD + 1 } else { 8 },
    }
}

#[test]
fn a_mix_gives_the_numbers_of_the_weighting_formulas() {
    let mut next = noise(0xCBBB_9D5D);
    let ends = [0u8, 1, 127, 128, 254, 255];
    for round in 0..if cfg!(miri) { 200 } else { 40_000 } {
        let wt = weight(&mut next);
        let sample = |next: &mut dyn FnMut() -> u32| match next() % 3 {
            0 => ends[(next() % 6) as usize],
            _ => next() as u8,
        };
        let (two, first, second) = (Mix::two(&wt), Mix::one(&wt, 0), Mix::one(&wt, 1));
        assert!(
            two.is_some() && first.is_some() && second.is_some(),
            "{wt:?}"
        );
        for _ in 0..16 {
            let (a, b) = (sample(&mut next), sample(&mut next));
            let got = two.map(|m| m.sample(a, b));
            assert_eq!(
                got,
                Some(weights::two(a, b, &wt)),
                "{round}: {a}, {b}, {wt:?}"
            );
            let got = first.map(|m| m.sample(a, b));
            let want = weights::one(a, wt.w[0], wt.o[0], wt.log_wd);
            assert_eq!(got, Some(want), "{round}: {a} alone, {wt:?}");
            let got = second.map(|m| m.sample(a, b));
            let want = weights::one(b, wt.w[1], wt.o[1], wt.log_wd);
            assert_eq!(got, Some(want), "{round}: {b} alone, {wt:?}");
        }
    }
}

#[test]
fn no_mix_is_made_past_what_its_lanes_hold() {
    let plain = Weight {
        w: [32767, -32768],
        o: [MOST_OFFSET, -MOST_OFFSET],
        log_wd: MOST_LOG_WD,
    };
    assert!(Mix::two(&plain).is_some());
    assert!(Mix::one(&plain, 0).is_some() && Mix::one(&plain, 1).is_some());
    assert_eq!(Mix::one(&plain, 2), None);
    let wide = [
        Weight {
            w: [32768, 1],
            ..plain
        },
        Weight {
            w: [1, -32769],
            ..plain
        },
        Weight {
            o: [MOST_OFFSET + 1, 0],
            ..plain
        },
        Weight {
            o: [0, -MOST_OFFSET - 1],
            ..plain
        },
        Weight {
            log_wd: MOST_LOG_WD + 1,
            ..plain
        },
        Weight {
            log_wd: u32::MAX,
            ..plain
        },
    ];
    for (i, wt) in wide.iter().enumerate() {
        assert_eq!(Mix::two(wt), None, "{wt:?}");
        // One prediction alone asks only of its own weight and offset.
        let alone = (Mix::one(wt, 0).is_some(), Mix::one(wt, 1).is_some());
        let want = match i {
            0 | 2 => (false, true),
            1 | 3 => (true, false),
            _ => (false, false),
        };
        assert_eq!(alone, want, "{wt:?}");
    }
}

/// One round of [`put_mixed`] beside its twin, with a mix of `wt` or, now and then, one at
/// the ends of what a [`Mix`] holds.
fn mixed<const W: usize, const P: usize>(next: &mut impl FnMut() -> u32) {
    let wt = weight(next);
    let made = match next() % 3 {
        0 => Mix::two(&wt),
        1 => Mix::one(&wt, 0),
        _ => Mix::one(&wt, 1),
    };
    let Some(mut m) = made else {
        panic!("no mix for {wt:?}");
    };
    if next().is_multiple_of(16) {
        let end = |n: u32| {
            if n.is_multiple_of(2) {
                i16::MAX
            } else {
                i16::MIN
            }
        };
        m = Mix {
            w: [end(next()), end(next())],
            round: 1 << 15,
            shift: next() % 17,
            offset: if next().is_multiple_of(2) {
                MOST_OFFSET
            } else {
                -MOST_OFFSET
            },
        };
    }
    let len = (next() % 700) as usize;
    let plane: Vec<u8> = (0..len).map(|_| next() as u8).collect();
    let flat = next().is_multiple_of(4);
    let mut sample = || if flat { 255 } else { next() as u8 };
    let p0: Vec<u8> = (0..P * P).map(|_| sample()).collect();
    let p1: Vec<u8> = (0..P * P).map(|_| sample()).collect();
    let stride = W + (next() % 24) as usize;
    let span = (W - 1) * stride + W;
    let first = (next() as usize) % (len.saturating_sub(span) + 1);
    let (first, stride) = match next() % 12 {
        0 => (first + (next() % 40) as usize, stride),
        1 => (first, (next() as usize) % W),
        2 => (usize::MAX - first, stride),
        _ => (first, stride),
    };
    let (mut a, mut b) = (plane.clone(), plane);
    put_mixed::<W, P>(&mut a, first, stride, (&p0, &p1), &m);
    put_mixed_twin::<W, P>(&mut b, first, stride, (&p0, &p1), &m);
    assert_eq!(a, b, "{W} from {first} every {stride} in {len}, {m:?}");
}

#[test]
fn weighted_blocks_match_their_twins() {
    let mut next = noise(0x629A_292A);
    for _ in 0..if cfg!(miri) { 60 } else { 4000 } {
        mixed::<16, 16>(&mut next);
        mixed::<8, 16>(&mut next);
        mixed::<4, 16>(&mut next);
        mixed::<8, 8>(&mut next);
        mixed::<4, 8>(&mut next);
        mixed::<2, 8>(&mut next);
    }
}

#[test]
fn a_weighted_block_is_written_to_its_rows_and_no_others() {
    // Two predictions of 100s and 200s, weights 3 and 1 over 4, offset 2 after: 127.
    let wt = Weight {
        w: [3, 1],
        o: [1, 2],
        log_wd: 1,
    };
    let m = Mix::two(&wt).unwrap();
    assert_eq!(m.sample(100, 200), 127);
    let mut plane = vec![7u8; 100];
    put_mixed::<4, 8>(&mut plane, 22, 10, (&[100; 64], &[200; 64]), &m);
    for (i, &s) in plane.iter().enumerate() {
        let inside = (2..6).contains(&(i / 10)) && (2..6).contains(&(i % 10));
        assert_eq!(s, if inside { 127 } else { 7 }, "sample {i}");
    }
}
