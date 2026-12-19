//! The filter at bS below 4 worked in bytes: against its twin where the samples across an
//! edge are any distance apart, which the thresholds of real streams never let through but
//! the arithmetic must still get right.

use super::*;

/// A generator of 32-bit numbers from `seed`.
fn generator(mut seed: u32) -> impl FnMut() -> u32 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    }
}

/// A sample: any byte, or one at or near an end or the middle of the range.
fn sample(next: &mut impl FnMut() -> u32) -> u8 {
    match next() % 3 {
        0 => [0, 1, 2, 126, 127, 128, 129, 253, 254, 255][(next() % 10) as usize],
        _ => next() as u8,
    }
}

#[test]
fn edges_of_samples_any_distance_apart_match_their_twins() {
    let mut next = generator(0x5BE0_CD19);
    let (mut up, mut down, mut kept) = (0usize, 0usize, 0usize);
    for round in 0..if cfg!(miri) { 60 } else { 60_000 } {
        // α and β of 255 pass every line but one whose samples are 255 apart.
        let wide = round % 4 != 0;
        let limit = |next: &mut dyn FnMut() -> u32| if wide { 255 } else { next() as u8 };
        let e = Edge {
            alpha: [limit(&mut next), limit(&mut next)],
            beta: [limit(&mut next), limit(&mut next)],
            tc0: std::array::from_fn(|_| (next() % 27) as i8 - 1),
            strong: round % 5 == 0,
        };
        let rows: [[u8; 16]; 8] =
            std::array::from_fn(|_| std::array::from_fn(|_| sample(&mut next)));
        let (mut a, mut b) = (rows, rows);
        let any = luma_edge(&mut a, &e);
        assert_eq!(any, luma_edge_twin(&mut b, &e), "{rows:?} {e:?}");
        assert_eq!(a, b, "{rows:?} {e:?}");
        for i in 0..16 {
            up += usize::from(a[3][i] > rows[3][i]);
            down += usize::from(a[3][i] < rows[3][i]);
            kept += usize::from(a[2][i] == rows[2][i]);
        }
        let [_, _, r2, r3, r4, r5, _, _] = rows;
        let rows = [r2, r3, r4, r5];
        let (mut a, mut b) = (rows, rows);
        let any = chroma_edge(&mut a, &e);
        assert_eq!(any, chroma_edge_twin(&mut b, &e), "{rows:?} {e:?}");
        assert_eq!(a, b, "{rows:?} {e:?}");
    }
    // p0 moved up often and down often, and p1 stayed often.
    if !cfg!(miri) {
        assert!(
            up > 100_000 && down > 100_000 && kept > 100_000,
            "{up} {down} {kept}"
        );
    }
}

#[test]
fn every_step_across_an_edge_matches_the_twin_at_every_tc0() {
    // Every p0 against every q0, p1 and q1 from a small set, at each tC0: 16 lines a go.
    let near = [0u8, 1, 64, 127, 128, 200, 254, 255];
    let step = if cfg!(miri) { 37 } else { 1 };
    for tc0 in (-1..=25).step_by(if cfg!(miri) { 13 } else { 1 }) {
        let e = Edge {
            alpha: [255; 2],
            beta: [255; 2],
            tc0: [tc0; 16],
            strong: false,
        };
        for p0 in (0..=255u8).step_by(step) {
            for q0 in (0..=255u8).step_by(16 * step) {
                for (k, p1) in near.into_iter().enumerate() {
                    let q1 = near[(k + usize::from(p0) + usize::from(q0 >> 4)) % 8];
                    let q0s: [u8; 16] = std::array::from_fn(|i| q0.wrapping_add(i as u8));
                    let rows = [[p1; 16], [p0; 16], q0s, [q1; 16]];
                    let (mut a, mut b) = (rows, rows);
                    assert_eq!(chroma_edge(&mut a, &e), chroma_edge_twin(&mut b, &e));
                    assert_eq!(a, b, "{rows:?} {tc0}");
                    let rows = [
                        [p1; 16], [q1; 16], [p1; 16], [p0; 16], q0s, [q1; 16], [p0; 16], [0; 16],
                    ];
                    let (mut a, mut b) = (rows, rows);
                    assert_eq!(luma_edge(&mut a, &e), luma_edge_twin(&mut b, &e));
                    assert_eq!(a, b, "{rows:?} {tc0}");
                }
            }
        }
    }
}
