use crate::tables::tx_type;
use crate::transform::{inverse_2d, inverse_2d_single};

/// Pseudo-random numbers from a seed, the same on every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }

    /// A value from `-limit` to `limit - 1`.
    fn within(&mut self, limit: i32) -> i32 {
        (self.next() % (2 * limit as u32)) as i32 - limit
    }
}

/// The transform types a square `4 << tx` wide takes here.
fn kinds(tx: usize) -> &'static [u8] {
    if tx == 3 {
        &[tx_type::DCT_DCT]
    } else {
        &[
            tx_type::DCT_DCT,
            tx_type::ADST_DCT,
            tx_type::DCT_ADST,
            tx_type::ADST_ADST,
        ]
    }
}

/// Runs both transforms on `dequant` and holds the lanes to the single one: the same
/// verdict, and with it in range the same residual. Gives the verdict.
fn same(dequant: &[i32], tx: usize, kind: u8, bit_depth: u8) -> bool {
    let (mut wide, mut single) = (vec![7; dequant.len()], vec![9; dequant.len()]);
    let ok = inverse_2d(dequant, tx, kind, bit_depth, &mut wide);
    let expected = inverse_2d_single(dequant, tx, kind, bit_depth, &mut single);
    assert_eq!(ok, expected, "tx {tx} kind {kind} at {bit_depth} bits");
    if ok {
        assert_eq!(wide, single, "tx {tx} kind {kind} at {bit_depth} bits");
    }
    ok
}

#[test]
fn lanes_give_the_single_transforms_results_and_verdicts() {
    let mut random = Random(2026);
    let (mut fine, mut out) = (0, 0);
    for bit_depth in [8u8, 10] {
        // What 7.12.3 clamps coefficients to.
        let limit = 1i32 << (7 + bit_depth);
        for tx in 0..4 {
            let n = (4usize << tx) * (4 << tx);
            for &kind in kinds(tx) {
                for round in 0..400 {
                    // Small to full-scale coefficients, in all of the block, its first
                    // rows, or a few places.
                    let scale = [8, 64, 600, 5000, limit][round % 5];
                    let filled = [n, n / 2, n / 4, 3, 1][(round / 5) % 5];
                    let mut dequant = vec![0; n];
                    for i in 0..filled {
                        let at = if filled > 3 {
                            i
                        } else {
                            random.next() as usize % n
                        };
                        dequant[at] = random.within(scale.min(limit));
                    }
                    if same(&dequant, tx, kind, bit_depth) {
                        fine += 1;
                    } else {
                        out += 1;
                    }
                }
            }
        }
    }
    // Both kinds of block were met, many times.
    assert!(fine > 2000 && out > 500, "{fine} in range, {out} out");
}

#[test]
fn the_largest_coefficients_everywhere_are_reported_alike() {
    for bit_depth in [8u8, 10] {
        let limit = 1i32 << (7 + bit_depth);
        for tx in 0..4 {
            let n = (4usize << tx) * (4 << tx);
            for &kind in kinds(tx) {
                for value in [limit - 1, -limit] {
                    same(&vec![value; n], tx, kind, bit_depth);
                    let signs: Vec<i32> = (0..n)
                        .map(|i| if i % 3 == 0 { -value } else { value })
                        .map(|v| v.clamp(-limit, limit - 1))
                        .collect();
                    same(&signs, tx, kind, bit_depth);
                    // One full-scale coefficient at each of the first places.
                    for at in 0..n.min(40) {
                        let mut one = vec![0; n];
                        one[at] = value;
                        same(&one, tx, kind, bit_depth);
                    }
                }
            }
        }
    }
}

#[test]
fn rows_of_zeros_are_left_out_and_come_back_as_zeros() {
    // Coefficients in the last four rows alone: the bands before them are skipped.
    let mut dequant = vec![0; 256];
    dequant[13 * 16 + 2] = 900;
    dequant[15 * 16] = -300;
    assert!(same(&dequant, 2, tx_type::DCT_DCT, 8));
    // None at all: zeros, whatever the residual held.
    let mut residual = vec![5; 1024];
    assert!(inverse_2d(
        &[0; 1024],
        3,
        tx_type::DCT_DCT,
        10,
        &mut residual
    ));
    assert!(residual.iter().all(|&r| r == 0));
}

#[test]
fn coefficients_past_the_clamp_go_through_the_single_transform() {
    // 100000 is past the 16 bits an 8-bit frame's coefficients are clamped to, and past the
    // 18 of a 10-bit one's rows: the lanes don't take them.
    let mut dequant = vec![0; 64];
    dequant[0] = 100_000;
    dequant[9] = -140_000;
    for bit_depth in [8, 10] {
        let (mut a, mut b) = (vec![0; 64], vec![0; 64]);
        let ok = inverse_2d(&dequant, 1, tx_type::ADST_DCT, bit_depth, &mut a);
        assert_eq!(
            ok,
            inverse_2d_single(&dequant, 1, tx_type::ADST_DCT, bit_depth, &mut b)
        );
        assert_eq!(a, b);
    }
}

#[test]
fn only_the_first_rows_are_read_where_the_rest_are_said_to_be_zero() {
    use crate::transform::inverse_2d_first;
    let mut random = Random(41);
    for bit_depth in [8u8, 10] {
        for tx in 0..4usize {
            let w = 4usize << tx;
            for rows in [1, 4, 5, 8, 12, 16, 32] {
                let rows = rows.min(w);
                // Zeros from the next multiple of 8 on are all the transform needs: what
                // lies past them is never read, so anything may.
                let held = rows.next_multiple_of(8).min(w);
                let mut dequant: Vec<i32> = (0..w * w).map(|_| random.within(300)).collect();
                dequant[rows * w..held * w].fill(0);
                let mut zeros = dequant.clone();
                zeros[held * w..].fill(0);
                let (mut some, mut all) = (vec![7; w * w], vec![9; w * w]);
                let ok = inverse_2d_first(&dequant, (tx, rows), 0, bit_depth, &mut some);
                assert_eq!(ok, inverse_2d(&zeros, tx, 0, bit_depth, &mut all));
                assert!(ok && some == all, "{bit_depth} {tx} {rows}");
            }
        }
    }
}
