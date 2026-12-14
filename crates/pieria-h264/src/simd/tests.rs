use super::*;

#[test]
fn transposes_match_their_twins_both_ways() {
    let mut seed = 0x9E37_79B9u32;
    for _ in 0..1000 {
        let rows: [[u8; 8]; 16] = std::array::from_fn(|_| {
            std::array::from_fn(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            })
        });
        let lanes = rows_to_lanes(&rows);
        assert_eq!(lanes, rows_to_lanes_twin(&rows));
        assert_eq!(lanes[3][5], rows[5][3]);
        assert_eq!(lanes_to_rows(&lanes), rows);
        assert_eq!(lanes_to_rows_twin(&lanes), rows);
    }
}

#[test]
fn the_4x4_inverse_transform_matches_its_twin() {
    let mut seed = 0x2545_F491u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for round in 0..20_000 {
        // Coefficients as scaled ones are, within 16 bits; small ones mostly, as in streams,
        // and now and then the extremes.
        let d: [i32; 16] = std::array::from_fn(|_| match (round % 4, next() % 8) {
            (0, 0) => 32767,
            (0, 1) => -32768,
            (1 | 2, _) => (next() % 2001) as i32 - 1000,
            _ => (next() % 65536) as i32 - 32768,
        });
        let px: [[u8; 4]; 4] = std::array::from_fn(|_| std::array::from_fn(|_| next() as u8));
        assert_eq!(idct4_add(&d, &px), idct4_add_twin(&d, &px), "{d:?}");
    }
}

/// Rows across an edge as streams give them: samples near one level, within `spread`, so that
/// the filter's tests pass on some lines and fail on others.
fn edge_rows<const K: usize>(next: &mut impl FnMut() -> u32) -> [[u8; 16]; K] {
    let base = (next() % 256) as i32;
    let spread = [1, 3, 8, 40, 255][(next() % 5) as usize];
    std::array::from_fn(|_| {
        std::array::from_fn(|_| {
            let d = (next() % (2 * spread + 1)) as i32 - spread as i32;
            (base + d).clamp(0, 255) as u8
        })
    })
}

/// An edge's thresholds: α of any byte, β as table 8-16 gives it (now and then any byte), tC0
/// as table 8-17 gives it or -1.
fn random_edge(next: &mut impl FnMut() -> u32) -> Edge {
    let wide = next().is_multiple_of(8);
    let beta = |n: u32| if wide { n as u8 } else { (n % 19) as u8 };
    Edge {
        alpha: [next() as u8, next() as u8],
        beta: [beta(next()), beta(next())],
        tc0: std::array::from_fn(|_| (next() % 27) as i8 - 1),
        strong: next().is_multiple_of(3),
    }
}

#[test]
fn deblocking_edges_match_their_twins() {
    let mut seed = 0x6A09_E667u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let (mut luma_filtered, mut chroma_filtered) = (0, 0);
    for _ in 0..50_000 {
        let e = random_edge(&mut next);
        let rows: [[u8; 16]; 8] = edge_rows(&mut next);
        let (mut a, mut b) = (rows, rows);
        let any = luma_edge(&mut a, &e);
        assert_eq!(any, luma_edge_twin(&mut b, &e), "{rows:?} {e:?}");
        assert_eq!(a, b, "{rows:?} {e:?}");
        assert_eq!((a[0], a[7]), (rows[0], rows[7]));
        luma_filtered += usize::from(a != rows);
        let rows: [[u8; 16]; 4] = edge_rows(&mut next);
        let (mut a, mut b) = (rows, rows);
        let any = chroma_edge(&mut a, &e);
        assert_eq!(any, chroma_edge_twin(&mut b, &e), "{rows:?} {e:?}");
        assert_eq!(a, b, "{rows:?} {e:?}");
        chroma_filtered += usize::from(a != rows);
    }
    // Both kinds of edge were filtered often, and left alone often.
    assert!((10_000..40_000).contains(&luma_filtered), "{luma_filtered}");
    assert!(
        (10_000..40_000).contains(&chroma_filtered),
        "{chroma_filtered}"
    );
}

#[test]
fn the_8x8_inverse_transform_matches_its_twin() {
    let mut seed = 0x3C6E_F372u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for round in 0..20_000 {
        // Scaled coefficients within 16 bits: small ones mostly, as in streams, a few large,
        // and now and then the extremes, which drive the sums past 16 bits.
        let d: [i32; 64] = std::array::from_fn(|i| match (round % 4, next() % 16) {
            (0, 0) => 32767,
            (0, 1) => -32768,
            (1, _) if i > 15 => 0,
            (1 | 2, _) => (next() % 2001) as i32 - 1000,
            _ => (next() % 65536) as i32 - 32768,
        });
        let px: [[u8; 8]; 8] = std::array::from_fn(|_| std::array::from_fn(|_| next() as u8));
        assert_eq!(idct8_add(&d, &px), idct8_add_twin(&d, &px), "{d:?}");
    }
}
