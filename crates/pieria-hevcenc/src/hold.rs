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

/// How many steps past the coarsest quantiser a block must be wanted before it goes without
/// levels.
const PAST: u8 = 0;

/// The most steps coarser than the picture's quantiser that such a block's vectors and modes are
/// chosen by. They take few bits, and by the price of a bit at the coarsest quantiser a block of
/// 64 was predicted from the wrong place, with nothing to mend it.
const SPARE: u8 = 18;

/// The part of a picture that the rate control's model of its bits counts as much as, beside the
/// blocks coded: the first ones have nothing else to go by, and say little of the rest.
const MODEL: u64 = 8;

/// The most a quantiser may differ from the one before it (7.4.9.14), for 8 bits.
pub(crate) const REACH: u8 = 25;

/// How coding tree block `column` of `row`, row `r` of `pic`, is quantised.
pub(crate) fn of<T: Sample>(pic: &Picture<T>, r: usize, column: usize, row: &Row<T>) -> Hold {
    let mut hold = Hold {
        qp: pic.qp(),
        before: row.before,
        said: false,
        bare: false,
        deltas: pic.shape.deltas,
        last: row.before,
        extra: 0,
    };
    if !hold.deltas {
        return hold;
    }
    let (finest, coarsest) = (pic.shape.finest, pic.shape.coarsest());
    // Finer where later pictures are predicted from the block, or it is smooth.
    let across = (pic.shape.coded[0] / 16).div_ceil(4).max(1);
    let steps = pic
        .steps
        .get(r * across + column)
        .filter(|_| column < across);
    let steps = steps.copied().unwrap_or(0);
    let own = hold.qp.saturating_add_signed(steps);
    hold.qp = own.clamp(finest, coarsest);
    if pic.most == u64::MAX {
        let least = hold.before.saturating_sub(REACH);
        let most = hold.before.saturating_add(REACH).min(coarsest);
        hold.qp = hold.qp.clamp(least, most);
        return hold;
    }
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
    // The blocks that a wave two blocks apart has coded by now, whether their bits are known
    // or not, and the rest are taken to take the bits the known ones did, and in part those the
    // rate control has the picture take, by what the look ahead has each cost; against what is
    // left for the rest of nine tenths of the picture's bits: as many steps of the quantiser,
    // an eighth of the bits each, as bring the one within the other. With nothing left, the
    // rest goes without levels.
    let rows = pic.shape.rows();
    let all: u64 = (0..rows).map(|i| cost(i, columns)).sum();
    let coded: u64 = (0..rows)
        .map(|i| cost(i, (column + 2 * r).saturating_sub(2 * i).min(columns)))
        .sum();
    let coded = coded.clamp(done, all);
    let took = u128::from(bits) + u128::from(pic.expected / MODEL);
    let by = u128::from((done + all / MODEL).max(1));
    let spent = u128::from(bits) + took * u128::from(coded - done) / by;
    let rest = all.saturating_sub(coded).max(1);
    let left = u128::from(pic.most / 10 * 9).saturating_sub(spent);
    let mut taking = took * u128::from(rest);
    let may = left * by;
    let mut steps = 0u8;
    while taking > may && steps <= coarsest + PAST {
        taking = taking * 7 / 8;
        steps += 1;
    }
    let wanted = hold.qp.saturating_add(steps);
    hold.bare = wanted > coarsest + PAST || left == 0;
    hold.extra = if hold.bare { steps.min(SPARE) } else { steps };
    let (least, most) = (
        hold.before.saturating_sub(REACH),
        hold.before.saturating_add(REACH),
    );
    hold.qp = wanted.min(coarsest).clamp(least, most.min(coarsest));
    hold
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pieria_core::Limits;

    use super::*;
    use crate::mvpred::Lists;
    use crate::params::{Header, Kind, Shape};
    use crate::plane::Source;
    use crate::tables::contexts::initial;

    /// How the first block of a picture is quantised that may take `most` bits, and is taken to
    /// take `expected` at the quantiser 30.
    fn first(most: u64, expected: u64) -> (u8, bool) {
        let hold = held(most, expected);
        (hold.qp, hold.bare)
    }

    fn held(most: u64, expected: u64) -> Hold {
        let mut shape = Shape::new([256, 128], 8, [25, 1], 3, &Limits::default()).unwrap();
        shape.deltas = true;
        let shape = Arc::new(shape);
        let header = Header {
            kind: Kind::I,
            key: true,
            reference: true,
            order: 0,
            kept: Vec::new(),
            qp: 30,
            thorough: false,
            weights: None,
        };
        let lists = Lists {
            kind: Kind::I,
            order: 0,
            refs: [0; 2],
        };
        let source = Source::<u8>::new(&shape, &[0; 256 * 128], &[0; 256 * 64]);
        let mut pic = Picture::new(&shape, header, 0, source, lists);
        (pic.most, pic.expected) = (most, expected);
        pic.costs = vec![vec![0, 100, 200, 300, 400]; 2];
        let mut row = Row::new(&shape, 0, initial(Kind::I, 30));
        row.before = 30;
        of(&pic, 0, 0, &row)
    }

    #[test]
    fn the_first_block_goes_by_what_the_picture_is_taken_to_take() {
        assert_eq!(first(100_000, 20_000), (30, false));
        assert_eq!(first(100_000, 90_000), (30, false));
        // Twice what is left without the tenth kept aside: six steps take an eighth each.
        assert_eq!(first(100_000, 180_000), (36, false));
        assert_eq!(first(1_000, 180_000), (51, true));
    }

    #[test]
    fn a_block_without_levels_is_still_chosen_with_care() {
        assert_eq!(held(100_000, 180_000).extra, 6);
        let hold = held(1_000, 180_000);
        assert!(hold.bare);
        assert_eq!(hold.extra, SPARE);
    }
}
