use pieria_core::{Limits, Threads};
use pieria_headers::dolby_vision::rpu::Frame;

use super::Quick;
use crate::testing::{DENOM, frame, identity, mmr, picture, poly, sequence};
use crate::{Composer, Picture, compose};

/// `picture` with its samples in the high bits of 16, `depth` of them, and chroma's in turn.
fn packed(picture: &Picture, depth: u8) -> Vec<u8> {
    let [y, cb, cr] = &picture.planes;
    let pairs = cb.iter().zip(cr).flat_map(|(b, r)| [b, r]);
    let samples = y.iter().chain(pairs);
    samples
        .flat_map(|s| (s << (16 - depth)).to_le_bytes())
        .collect()
}

/// Any codes of 10 bits.
fn noise(size: [u32; 2]) -> Picture {
    let next = std::cell::Cell::new(7u32);
    picture(size, |_, _, _| {
        next.set(next.get().wrapping_mul(1_103_515_245).wrapping_add(12_345));
        (next.get() >> 16) as u16 % 1024
    })
}

/// Pieces of every kind: curves for luma, regressions of all three orders, one beside a polynomial.
fn pieces() -> Frame {
    let first = [0.1, 0.9, 0.05, -0.2, 0.1, 0.15, -0.1];
    let second = [-0.1, 0.2, 0.05, 0.3, -0.15, 0.1, 0.02];
    let third = [0.05, -0.1, 0.02, 0.1, 0.2, -0.3, 0.1];
    frame(
        [vec![0, 300, 723], vec![20, 380, 600], vec![0, 512, 511]],
        [
            vec![poly(&[0.0, 1.3, -0.4]), poly(&[0.02, 1.0])],
            vec![mmr(0.05, &[first, second, third]), mmr(-0.02, &[second])],
            vec![poly(&[0.1, 0.8]), mmr(0.2, &[third, first])],
        ],
    )
}

#[test]
fn whole_pictures_come_out_as_the_composers() {
    let limits = Limits::default();
    for (what, depth) in [(identity(), 12), (pieces(), 12), (pieces(), 10)] {
        let composer = Composer::new(&sequence(10, depth, DENOM), &what).unwrap();
        let quick = Quick::new(&composer);
        assert_eq!(quick.depths(), [10, depth]);
        // Rows shorter and longer than what is taken through at once, sides odd and even.
        for size in [[1, 1], [2, 3], [5, 2], [63, 5], [64, 6], [67, 9], [130, 33]] {
            let base = noise(size);
            let given = packed(&base, 10);
            let exact = packed(&compose(&composer, &base, &limits).unwrap(), depth);
            let made = [1, 3, 8].map(|threads| {
                let (threads, mut out) = (Threads::new(threads), vec![1; 3]);
                quick
                    .picture(&given, size, threads, &limits, &mut out)
                    .unwrap();
                out
            });
            assert!(made.iter().all(|m| *m == made[0]), "{size:?}");
            let codes = |bytes: &[u8]| -> Vec<u16> {
                let samples = bytes.as_chunks::<2>().0.iter();
                samples
                    .map(|s| u16::from_le_bytes(*s) >> (16 - depth))
                    .collect()
            };
            let (exact, made) = (codes(&exact), codes(&made[0]));
            assert_eq!(exact.len(), made.len());
            let apart: Vec<u16> = (exact.iter().zip(&made))
                .map(|(a, b)| a.abs_diff(*b))
                .collect();
            // 32-bit floats fall on the other side of a half now and then.
            let off = apart.iter().filter(|&&by| by > 0).count();
            assert!(apart.iter().all(|&by| by <= 1), "{size:?}");
            assert!(off * 200 <= apart.len(), "{off} of {}", apart.len());
        }
    }
}

#[test]
fn numbers_out_of_all_proportion_stay_within_the_codes() {
    let large = [65_000.0; 7];
    let small = [-65_000.0; 7];
    let one = || vec![poly(&[0.0, 1.0])];
    let bounds = [vec![0, 1023], vec![0, 1023], vec![0, 1023]];
    let what = frame(
        bounds,
        [
            one(),
            vec![mmr(65_000.0, &[large, large, large])],
            vec![mmr(-65_000.0, &[small, small, small])],
        ],
    );
    let limits = Limits::default();
    let composer = Composer::new(&sequence(10, 12, DENOM), &what).unwrap();
    let base = noise([40, 6]);
    let mut out = Vec::new();
    let quick = Quick::new(&composer);
    let threads = Threads::ONE;
    let given = packed(&base, 10);
    quick
        .picture(&given, [40, 6], threads, &limits, &mut out)
        .unwrap();
    assert_eq!(
        out,
        packed(&compose(&composer, &base, &limits).unwrap(), 12)
    );
    // A picture of another size is refused.
    let mut refuse = |size| quick.picture(&given, size, threads, &limits, &mut out);
    assert!(refuse([40, 8]).is_err());
    assert!(refuse([0, 6]).is_err());
}
