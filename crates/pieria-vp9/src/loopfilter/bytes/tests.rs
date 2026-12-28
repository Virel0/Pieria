use crate::twins::{SQUARE, edges};

/// Samples that are flat, steep or noisy by turns across an edge in the middle, a line at a
/// time, from `next`.
fn samples(next: &mut impl FnMut() -> i32, along: bool) -> [u8; SQUARE * SQUARE] {
    let mut samples = [0; SQUARE * SQUARE];
    for line in 0..SQUARE {
        let base = next() & 255;
        let spread = [0, 1, 2, 6, 40, 255][(next() % 6) as usize];
        let step = [0, 0, 3, 30, 200][(next() % 5) as usize];
        // Noise past the four samples next to the edge alone keeps the widest filter out.
        let near = next() % 3 == 0;
        for k in 0..SQUARE {
            let quiet = near && (8..16).contains(&k);
            let noise = if spread > 0 && !quiet {
                next() % (spread + 1) - spread / 2
            } else {
                0
            };
            let edge = if k >= SQUARE / 2 { step } else { 0 };
            let at = if along {
                k * SQUARE + line
            } else {
                line * SQUARE + k
            };
            samples[at] = (base + noise + edge).clamp(0, 255) as u8;
        }
    }
    samples
}

#[test]
fn two_edges_at_once_are_the_lines_one_by_one() {
    let mut seed = 0x0BAD_5EED_1234_5678u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 33) as i32
    };
    // How many lines each reach of a filter left alone and changed.
    let mut changed = [[0usize; 2]; 4];
    for round in 0..if cfg!(miri) { 48 } else { 12000 } {
        let along = round % 2 == 0;
        let reaches = [(round / 2 % 4) as u8, (round / 8 % 4) as u8];
        let limits = [(); 2].map(|()| {
            let (lvl, shift) = (next() % 64, next() % 3);
            let limit = (lvl >> shift).max(1);
            [limit, 2 * (lvl + 2) + limit, lvl >> 4].map(|k| k as u8)
        });
        let old = samples(&mut next, along);
        let [vector, plain, worded] = edges(&old, along, reaches, limits);
        assert_eq!(vector, plain, "round {round}: {reaches:?}, {limits:?}");
        assert_eq!(plain, worded, "round {round}: {reaches:?}, {limits:?}");
        for (edge, reach) in reaches.into_iter().enumerate() {
            for line in 4 + 8 * edge..12 + 8 * edge {
                let same = (0..SQUARE).all(|k| {
                    let at = if along {
                        k * SQUARE + line
                    } else {
                        line * SQUARE + k
                    };
                    plain[at] == old[at]
                });
                changed[usize::from(reach)][usize::from(!same)] += 1;
            }
        }
    }
    assert_eq!(changed[0][1], 0);
    let [_, filtered @ ..] = changed;
    assert!(
        cfg!(miri) || filtered.as_flattened().iter().all(|&n| n > 5000),
        "{changed:?}"
    );
}
