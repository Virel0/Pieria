use super::*;
use crate::mc::interp::{chroma_to_twin, luma_to_twin};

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

/// A place in a plane of `len` samples for `n` rows of `w`: mostly one where they fit, now
/// and then one where the last don't, the rows overlap, or the sums pass a `usize`.
fn place(next: &mut impl FnMut() -> u32, len: usize, (w, n): (usize, usize)) -> (usize, usize) {
    let stride = w + (next() % 24) as usize;
    let span = (n - 1) * stride + w;
    let first = (next() as usize) % (len.saturating_sub(span) + 1);
    match next() % 14 {
        0 => (first + (next() % 60) as usize, stride),
        1 => (first, (next() as usize) % w),
        2 => (usize::MAX - first, stride),
        3 => (first, usize::MAX - stride),
        _ => (first, stride),
    }
}

/// One round of [`luma_to`] beside its twin for a block `W` wide: planes of any bytes, a
/// source and a place that mostly fit, any fraction, alone or averaged.
fn luma_round<const W: usize, const RW: usize, const N: usize>(
    next: &mut impl FnMut() -> u32,
) -> bool {
    let reference: Vec<u8> = (0..900 + next() % 300).map(|_| next() as u8).collect();
    let picture: Vec<u8> = (0..500 + next() % 300).map(|_| next() as u8).collect();
    let (origin, stride) = place(next, reference.len(), (RW, N));
    let src = Src {
        data: &reference,
        origin,
        stride,
    };
    let at = place(next, picture.len(), (W, W));
    let frac = ((next() % 4) as u8, (next() % 4) as u8);
    let with_mean = next().is_multiple_of(2);
    let (mut a, mut b) = (picture.clone(), picture.clone());
    let did = luma_to::<W, RW, N>(&mut a, at, src, frac, with_mean);
    let twin = luma_to_twin::<W, RW, N>(&mut b, at, src, frac, with_mean);
    assert_eq!(
        did, twin,
        "{W} from {origin}/{stride} to {at:?} at {frac:?}"
    );
    assert_eq!(a, b, "{W} from {origin}/{stride} to {at:?} at {frac:?}");
    if !did {
        assert_eq!(a, picture, "a block refused is not written");
    }
    did
}

/// [`luma_round`] for chroma.
fn chroma_round<const W: usize, const RW: usize, const N: usize>(
    next: &mut impl FnMut() -> u32,
) -> bool {
    let reference: Vec<u8> = (0..300 + next() % 200).map(|_| next() as u8).collect();
    let picture: Vec<u8> = (0..200 + next() % 200).map(|_| next() as u8).collect();
    let (origin, stride) = place(next, reference.len(), (RW, N));
    let src = Src {
        data: &reference,
        origin,
        stride,
    };
    let at = place(next, picture.len(), (W, W));
    let (fx, fy) = ((next() % 8) as u16, (next() % 8) as u16);
    let weights = [(8 - fx) * (8 - fy), fx * (8 - fy), (8 - fx) * fy, fx * fy];
    let with_mean = next().is_multiple_of(2);
    let (mut a, mut b) = (picture.clone(), picture.clone());
    let did = chroma_to::<W, RW, N>(&mut a, at, src, weights, with_mean);
    let twin = chroma_to_twin::<W, RW, N>(&mut b, at, src, weights, with_mean);
    assert_eq!(
        did, twin,
        "{W} from {origin}/{stride} to {at:?}, {weights:?}"
    );
    assert_eq!(a, b, "{W} from {origin}/{stride} to {at:?}, {weights:?}");
    if !did {
        assert_eq!(a, picture, "a block refused is not written");
    }
    did
}

#[test]
fn predictions_written_straight_match_their_twins() {
    let mut next = noise(0x2F6E_2B1D);
    // Under Miri every load and store is checked, and a few hundred rounds reach every
    // kernel at every width.
    let rounds = if cfg!(miri) { 40 } else { 4000 };
    let mut did = [0usize; 6];
    for _ in 0..rounds {
        did[0] += usize::from(luma_round::<16, 24, 21>(&mut next));
        did[1] += usize::from(luma_round::<8, 16, 13>(&mut next));
        did[2] += usize::from(luma_round::<4, 16, 9>(&mut next));
        did[3] += usize::from(chroma_round::<8, 16, 9>(&mut next));
        did[4] += usize::from(chroma_round::<4, 8, 5>(&mut next));
        did[5] += usize::from(chroma_round::<2, 4, 3>(&mut next));
    }
    // Most rounds fit; luma's also refuse the mean of a quarter sample, three in eight.
    for (i, n) in did.into_iter().enumerate() {
        let most = if i < 3 { rounds / 4 } else { rounds / 3 };
        assert!(n > most && n < rounds, "{i}: {n} of {rounds}");
    }
}

#[test]
fn every_fraction_of_every_width_matches_its_twin_alone_and_averaged() {
    let mut next = noise(0x6C07_8965);
    let reference: Vec<u8> = (0..21 * 40 + 24).map(|_| next() as u8).collect();
    let picture: Vec<u8> = (0..16 * 30).map(|_| next() as u8).collect();
    let src = Src {
        data: &reference,
        origin: 7,
        stride: 40,
    };
    let mut done = 0;
    for frac in 0..16u8 {
        for with_mean in [false, true] {
            let f = (frac % 4, frac / 4);
            let check = |did: bool, twin: bool, a: &[u8], b: &[u8]| {
                assert_eq!(did, twin, "{f:?} {with_mean}");
                assert_eq!(did, !with_mean || single(f), "{f:?} {with_mean}");
                assert_eq!(a, b, "{f:?} {with_mean}");
                assert_eq!(did, a != picture, "{f:?} {with_mean}");
                usize::from(did)
            };
            let (mut a, mut b) = (picture.clone(), picture.clone());
            let did = luma_to::<16, 24, 21>(&mut a, (3, 30), src, f, with_mean);
            let twin = luma_to_twin::<16, 24, 21>(&mut b, (3, 30), src, f, with_mean);
            done += check(did, twin, &a, &b);
            let (mut a, mut b) = (picture.clone(), picture.clone());
            let did = luma_to::<8, 16, 13>(&mut a, (3, 30), src, f, with_mean);
            let twin = luma_to_twin::<8, 16, 13>(&mut b, (3, 30), src, f, with_mean);
            done += check(did, twin, &a, &b);
            let (mut a, mut b) = (picture.clone(), picture.clone());
            let did = luma_to::<4, 16, 9>(&mut a, (3, 30), src, f, with_mean);
            let twin = luma_to_twin::<4, 16, 9>(&mut b, (3, 30), src, f, with_mean);
            done += check(did, twin, &a, &b);
        }
    }
    assert_eq!(done, 3 * (16 + 4));
}

#[test]
fn sizes_the_filters_cannot_load_are_refused() {
    // A window narrower or shorter than the filters reach, whatever the planes hold.
    let reference = vec![1u8; 2000];
    let mut picture = vec![2u8; 600];
    let src = Src {
        data: &reference,
        origin: 0,
        stride: 40,
    };
    assert!(!luma_to::<16, 16, 21>(
        &mut picture,
        (0, 30),
        src,
        (2, 2),
        false
    ));
    assert!(!luma_to::<16, 24, 16>(
        &mut picture,
        (0, 30),
        src,
        (2, 2),
        false
    ));
    assert!(!luma_to::<8, 12, 13>(
        &mut picture,
        (0, 30),
        src,
        (0, 0),
        false
    ));
    assert!(!chroma_to::<8, 8, 9>(
        &mut picture,
        (0, 30),
        src,
        [16, 16, 16, 16],
        false
    ));
    assert!(!chroma_to::<4, 8, 4>(
        &mut picture,
        (0, 30),
        src,
        [64, 0, 0, 0],
        false
    ));
    assert!(!luma_to_twin::<16, 16, 21>(
        &mut picture,
        (0, 30),
        src,
        (2, 2),
        false
    ));
    assert!(!luma_to_twin::<16, 24, 16>(
        &mut picture,
        (0, 30),
        src,
        (2, 2),
        false
    ));
    assert!(!chroma_to_twin::<8, 8, 9>(
        &mut picture,
        (0, 30),
        src,
        [16, 16, 16, 16],
        false
    ));
    assert!(!chroma_to_twin::<4, 8, 4>(
        &mut picture,
        (0, 30),
        src,
        [64, 0, 0, 0],
        false
    ));
    assert_eq!(picture, vec![2u8; 600]);
}
