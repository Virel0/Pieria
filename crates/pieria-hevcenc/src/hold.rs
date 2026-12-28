//! Holding a picture to the bits it may take while it is coded: each coding tree block takes
//! the picture's quantiser, or a coarser one if the blocks done would bring the picture past
//! its bits, and past the coarsest it goes without levels.
//!
//! What a block goes by is the same whatever the threads do: its own row's bits so far, and
//! those of each row above as far as the wave of rows has it for certain: two blocks further
//! in the row above, and one more for each row up from there.

use crate::analyse::Hold;
use crate::picture::Picture;
use crate::row::Row;
use crate::sample::Sample;
use crate::tables::MAX_QP;

/// How many steps past the coarsest quantiser a block must be wanted before it goes without
/// levels.
const PAST: u8 = 0;

/// The most a quantiser may differ from the one before it (7.4.9.14), for 8 bits.
const REACH: u8 = 25;

/// How coding tree block `column` of `row`, row `r` of `pic`, is quantised.
pub(crate) fn of<T: Sample>(pic: &Picture<T>, r: usize, column: usize, row: &Row<T>) -> Hold {
    let mut hold = Hold {
        qp: pic.header.qp,
        before: row.before,
        said: false,
        bare: false,
        deltas: pic.shape.deltas,
    };
    if !hold.deltas || pic.most == u64::MAX {
        return hold;
    }
    // Finer where later pictures are predicted from the block, or it is smooth.
    let across = (pic.shape.coded[0] / 16).div_ceil(4).max(1);
    let steps = pic
        .steps
        .get(r * across + column)
        .filter(|_| column < across);
    let steps = steps.copied().unwrap_or(0);
    hold.qp = hold.qp.saturating_add_signed(steps).min(MAX_QP);
    let columns = pic.shape.columns();
    // What the look ahead has the first `count` blocks of row `row` cost.
    let cost = |row: usize, count: usize| {
        let row = pic.costs.get(row);
        row.and_then(|row| row.get(count)).copied().unwrap_or(0)
    };
    let (mut bits, mut done) = (row.bits(), cost(r, column));
    for up in 1..=r {
        let known = (column + up + 1).min(columns);
        let last = pic
            .rows
            .get(r - up)
            .and_then(|row| row.below.get(known.wrapping_sub(1)));
        bits += last
            .and_then(|below| below.get())
            .map_or(0, |below| below.bits);
        done += cost(r - up, known);
    }
    if done == 0 {
        return hold;
    }
    // The blocks that a wave two blocks apart has coded by now, whether their bits are known
    // or not, and the rest are taken to take the bits the known ones did, by what the look
    // ahead has each cost; against what is left for the rest of nine tenths of the picture's
    // bits: as many steps of the quantiser, an eighth of the bits each, as bring the one within
    // the other. With nothing left, the rest goes without levels.
    let rows = pic.shape.rows();
    let all: u64 = (0..rows).map(|i| cost(i, columns)).sum();
    let coded: u64 = (0..rows)
        .map(|i| cost(i, (column + 2 * r).saturating_sub(2 * i).min(columns)))
        .sum();
    let coded = coded.clamp(done, all);
    let spent = u128::from(bits) * u128::from(coded) / u128::from(done);
    let rest = all.saturating_sub(coded).max(1);
    let left = u128::from(pic.most / 10 * 9).saturating_sub(spent);
    let mut taking = u128::from(bits) * u128::from(rest);
    let may = left * u128::from(done);
    let mut steps = 0u8;
    while taking > may && steps <= MAX_QP + PAST {
        taking = taking * 7 / 8;
        steps += 1;
    }
    let wanted = hold.qp.saturating_add(steps);
    hold.bare = wanted > MAX_QP + PAST || left == 0;
    let (least, most) = (
        hold.before.saturating_sub(REACH),
        hold.before.saturating_add(REACH),
    );
    hold.qp = wanted.min(MAX_QP).clamp(least, most.min(MAX_QP));
    hold
}
