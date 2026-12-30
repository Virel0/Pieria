use super::*;

#[test]
fn a_step_is_spread_and_texture_is_left() {
    // A step of 4 between flat halves: a0 is 2, d is 5 × -2 / 8 towards zero, within the
    // clip of -2.
    assert_eq!(pair([10, 10, 10, 10, 14, 14, 14, 14], 8), Some((11, 13)));
    // The same step isn't touched at a quantizer it is not below.
    assert_eq!(pair([10, 10, 10, 10, 14, 14, 14, 14], 2), None);
    // Where the samples beside the edge vary as much as the step, nothing changes.
    assert_eq!(pair([10, 18, 10, 18, 22, 30, 22, 30], 31), None);
    // No step, no change.
    assert_eq!(pair([9; 8], 31), None);
}

/// The horizontal and the vertical edge filters agree on the same samples, turned.
#[test]
fn rows_and_columns_filter_alike() {
    let mut seed = 0x1234_5678u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for round in 0..300 {
        // Eight lines of sixteen samples with an edge after the fourth line.
        let mut rows = [[0u8; 16]; 8];
        for (j, row) in rows.iter_mut().enumerate() {
            for v in row.iter_mut() {
                let step = if j >= 4 { 6 + (round % 9) as u8 } else { 0 };
                *v = 100 + step + (next() % 5) as u8;
            }
        }
        let pq = 1 + round % 31;
        let mut across: Vec<u8> = rows.iter().flatten().copied().collect();
        edge_row(&mut across, 4 * 16, 16, 16, pq, |_| true);
        // The same samples turned: each column of the rows is a line of eight.
        let mut turned = vec![0u8; 16 * 8];
        for (j, row) in rows.iter().enumerate() {
            for (i, &v) in row.iter().enumerate() {
                turned[i * 8 + j] = v;
            }
        }
        for segment in 0..4 {
            edge_column(&mut turned, segment * 4 * 8 + 4, 8, pq);
        }
        for j in 0..8 {
            for i in 0..16 {
                assert_eq!(across[j * 16 + i], turned[i * 8 + j], "round {round}");
            }
        }
    }
}

#[test]
fn only_wanted_segments_change() {
    let mut data = vec![50u8; 8 * 8];
    data[4 * 8..].fill(56);
    let before = data.clone();
    edge_row(&mut data, 4 * 8, 8, 8, 20, |segment| segment == 1);
    assert_eq!(&data[..3 * 8 + 4], &before[..3 * 8 + 4]);
    assert_eq!(&data[3 * 8 + 4..4 * 8], &[51; 4]);
    assert_eq!(&data[4 * 8..4 * 8 + 4], &[56; 4]);
    assert_eq!(&data[4 * 8 + 4..5 * 8], &[55; 4]);
}
