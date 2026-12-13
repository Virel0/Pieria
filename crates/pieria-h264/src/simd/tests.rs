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
