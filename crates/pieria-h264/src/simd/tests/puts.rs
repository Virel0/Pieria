//! Predictions written straight to their place in a plane, against the twins' written there.

use super::*;
use crate::twins;

/// A generator of 32-bit numbers from `seed`.
fn generator(mut seed: u32) -> impl FnMut() -> u32 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    }
}

/// Whether this processor writes predictions straight to a plane that has room for them.
fn writes() -> bool {
    #[cfg(target_arch = "x86_64")]
    return x86::has_ssse3();
    #[cfg(not(target_arch = "x86_64"))]
    false
}

#[test]
fn luma_written_to_a_plane_matches_the_twin_and_nothing_else_changes() {
    let mut next = generator(0x243F_6A88);
    for round in 0..if cfg!(miri) { 1 } else { 60 } {
        let win: [u8; 504] = window_bytes(round, &mut next);
        let plane: [u8; 800] = window_bytes(round + 1, &mut next);
        for wh in [(16, 16), (16, 8), (8, 16), (8, 8), (4, 8), (4, 4)] {
            for fractions in (1..16).map(|i| (i % 4, i / 4)) {
                let tight = next().is_multiple_of(2);
                let at = ((next() % 60) as usize, 16 + (next() % 30) as usize);
                let (done, [a, b]) = twins::luma_put(&plane, at, (&win, tight), fractions, wh);
                assert_eq!(a, b, "{wh:?} {fractions:?} at {at:?}");
                assert_eq!(done, writes(), "{wh:?} {fractions:?} at {at:?}");
            }
        }
        // Rows that would share samples, or pass the plane's end.
        for at in [
            (0, 3),
            (799, 16),
            (0, 800),
            (usize::MAX, 16),
            (0, usize::MAX),
        ] {
            let (done, [a, b]) = twins::luma_put(&plane, at, (&win, false), (1, 2), (8, 8));
            assert!(!done && a == b, "{at:?}");
        }
    }
}

#[test]
fn chroma_written_to_its_planes_matches_the_twin_and_nothing_else_changes() {
    let mut next = generator(0x85A3_08D3);
    for round in 0..if cfg!(miri) { 1 } else { 60 } {
        let wins: [[u8; 216]; 2] = std::array::from_fn(|c| window_bytes(round + c, &mut next));
        let planes: [[u8; 240]; 2] = std::array::from_fn(|c| window_bytes(round + c, &mut next));
        let (wins, planes) = (wins.each_ref(), planes.each_ref().map(|p| &p[..]));
        for wh in [(8, 8), (8, 4), (4, 8), (4, 4), (2, 2)] {
            for eighths in (1..64u16).map(|i| (i % 8, i / 8)) {
                let tight = next().is_multiple_of(2);
                let at = ((next() % 30) as usize, 8 + (next() % 20) as usize);
                let (done, [a, b]) = twins::chroma_put(planes, at, (wins, tight), eighths, wh);
                assert_eq!(a, b, "{wh:?} {eighths:?} at {at:?}");
                assert_eq!(done, writes(), "{wh:?} {eighths:?} at {at:?}");
            }
        }
        // One of the planes too short: neither is written.
        let short = [planes[0], &planes[1][..50]];
        for wh in [(8, 8), (4, 4), (2, 2)] {
            let (done, [a, b]) = twins::chroma_put(short, (0, 8), (wins, false), (3, 5), wh);
            assert!(!done && a == b, "{wh:?}");
        }
    }
}

#[test]
fn means_of_narrow_rows_are_rounded_up() {
    for x in 0..=255u8 {
        for z in 0..=255u8 {
            let want = ((u16::from(x) + u16::from(z) + 1) >> 1) as u8;
            let (a, b) = ([x, 0, 255, x, z, 1, x, 254], [z, 0, 255, 0, x, 2, 255, 255]);
            let out = mean(&a, &b);
            assert_eq!((out[0], out[4]), (want, want), "{x} {z}");
            assert_eq!((out[1], out[2], out[5], out[7]), (0, 255, 2, 255));
            assert_eq!(out[3], x.div_ceil(2));
            assert_eq!(mean(&[x, z], &[z, x]), [want; 2]);
            let words = [a, b].map(u64::from_le_bytes);
            assert_eq!(block::mean_word_twin(words[0], words[1]).to_le_bytes(), out);
        }
        if cfg!(miri) && x == 1 {
            return;
        }
    }
}
