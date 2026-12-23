use super::Room;
use crate::coeffs::GOLOMB_ABOVE;
use crate::tables::{COEFF_BASE_CTX_OFFSET, MAG_REF_OFFSET, SIG_REF_DIFF_OFFSET, scan};

/// `get_coeff_base_ctx( )` (8.3.2) of the 2D class, not at the end of block.
fn base_context(quant: &[u32], tx: usize, pos: usize) -> usize {
    let bwl = tx + 2;
    let size = 1usize << bwl;
    let (row, col) = (pos >> bwl, pos & (size - 1));
    if row == 0 && col == 0 {
        return 0;
    }
    let mut mag = 0;
    for &[dr, dc] in SIG_REF_DIFF_OFFSET.as_chunks::<2>().0.iter().take(5) {
        let (rr, rc) = (row + usize::from(dr), col + usize::from(dc));
        if rr < size && rc < size {
            mag += quant.get((rr << bwl) + rc).copied().unwrap_or(0).min(3);
        }
    }
    let ctx = ((mag + 1) >> 1).min(4) as usize;
    let offset = COEFF_BASE_CTX_OFFSET
        .get(tx * 25 + row.min(4) * 5 + col.min(4))
        .copied()
        .unwrap_or(0);
    ctx + usize::from(offset)
}

/// The `coeff_br` context (8.3.2) of the 2D class.
fn br_context(quant: &[u32], tx: usize, pos: usize) -> usize {
    let bwl = tx + 2;
    let size = 1usize << bwl;
    let (row, col) = (pos >> bwl, pos & (size - 1));
    let mut mag = 0;
    for &[dr, dc] in MAG_REF_OFFSET.as_chunks::<2>().0.iter().take(3) {
        let (rr, rc) = (row + usize::from(dr), col + usize::from(dc));
        if rr < size && rc < size {
            mag += quant
                .get(rr * size + rc)
                .copied()
                .unwrap_or(0)
                .min(GOLOMB_ABOVE + 1);
        }
    }
    let mag = ((mag + 1) >> 1).min(6) as usize;
    if pos == 0 {
        mag
    } else if row < 2 && col < 2 {
        mag + 7
    } else {
        mag + 14
    }
}

/// Numbers from a fixed seed, 0 to `below - 1`.
fn random(state: &mut u64, below: u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 33) % below
}

/// Holds the contexts of `levels` to those the specification's process gives, one position
/// after another from the end of block back, from the levels coded so far.
fn same(room: &mut Room, levels: &[i32], tx: usize) {
    let order = scan(tx);
    let level = |c: usize| levels[usize::from(order[c])].unsigned_abs();
    let Some(last) = (0..levels.len()).rev().find(|&c| level(c) != 0) else {
        return;
    };
    let [base, br] = room.contexts(levels, tx, usize::from(order[last]));
    let mut coded = vec![0u32; levels.len()];
    for c in (0..=last).rev() {
        let pos = usize::from(order[c]);
        let expected = base_context(&coded, tx, pos);
        assert_eq!(usize::from(base[pos]), expected, "base {tx} {pos}");
        let expected = br_context(&coded, tx, pos);
        assert_eq!(usize::from(br[pos]), expected, "br {tx} {pos}");
        coded[pos] = level(c).min(GOLOMB_ABOVE + 1);
    }
}

#[test]
fn contexts_are_those_of_the_levels_coded_so_far() {
    let mut state = 31;
    // One room for all, so that each block finds what the one before left.
    let mut room = Room::default();
    for _ in 0..if cfg!(miri) { 1 } else { 60 } {
        for tx in [3, 0, 2, 1] {
            let n = (4usize << tx) * (4 << tx);
            for reach in [1u64, 2, 5, 40, 1 << 20] {
                for end in [1, 2, n / 9 + 1, n / 2, n] {
                    let mut levels = vec![0; n];
                    for &pos in &scan(tx)[..end] {
                        let level = random(&mut state, 2 * reach + 1) as i32;
                        levels[usize::from(pos)] = level - reach as i32;
                    }
                    same(&mut room, &levels, tx);
                }
            }
            // The largest sums everywhere.
            same(&mut room, &vec![-(1 << 20); n], tx);
        }
    }
}

#[test]
fn a_context_reads_nothing_coded_after_its_position() {
    // What working the contexts out from the whole block rests on.
    for tx in 0..4 {
        let side = 4usize << tx;
        let mut place = vec![0; side * side];
        for (c, &pos) in scan(tx).iter().enumerate() {
            place[usize::from(pos)] = c;
        }
        let base = SIG_REF_DIFF_OFFSET.as_chunks::<2>().0.iter().take(5);
        let br = MAG_REF_OFFSET.as_chunks::<2>().0.iter().take(3);
        for &[down, right] in base.chain(br) {
            for row in 0..side - usize::from(down) {
                for col in 0..side - usize::from(right) {
                    let read = (row + usize::from(down)) * side + col + usize::from(right);
                    assert!(place[read] > place[row * side + col]);
                }
            }
        }
    }
}
