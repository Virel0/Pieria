//! What a picture's rows hold back to stay within the bits it may take: how much is known of what
//! its macroblocks took, in bits and in the bins that say how far it is padded, and how much
//! coarser the rest has to be.

use crate::analyse::RAW_BITS;
use crate::bits::most_bins;
use crate::blocks::{level_bins, level_bits_and_sizes};
use crate::cost::THRIFT;
use crate::edge::Measure;
use crate::mb::{Kind, Mb};
use crate::picture::Picture;
use crate::row::{AHEAD, BELOW};
use crate::tables::MAX_QP;

/// How many macroblocks are coded between looks at how many bits the picture takes, fewer in
/// pictures less than four times as wide.
pub(crate) const HOLD: usize = 8;

/// The bits any macroblock may take, whatever is left for its picture.
const ONE: u64 = 16;

/// About how many bins a macroblock's syntax takes but for its levels.
const SYNTAX_BINS: u32 = 16;

/// How many bits a macroblock's bins may stand for past its own and not be too many, for
/// [`crate::edge::Bottom::dense`]: half of what it brings its picture ([`most_bins`]), to be sure.
pub(crate) const SPARE: u32 = 36;

/// About how many bits a macroblock with these `levels` takes, and how many bins.
pub(crate) fn estimate(mb: &Mb, levels: &[i16]) -> [u64; 2] {
    match mb.kind {
        Kind::Skip => [1; 2],
        Kind::IPcm => [RAW_BITS, SYNTAX_BINS].map(u64::from),
        _ => {
            let (bits, sizes) = level_bits_and_sizes(levels, 16);
            let bits = 8 + bits;
            // Levels of size 8 or less have no more bins than their bits allow: they needn't be
            // counted, and are taken to have as many as are no matter.
            let bins = if sizes <= 8 {
                4 * (bits + SPARE) / 3
            } else {
                let eights = if mb.transform_8x8 { mb.cbp & 15 } else { 0 };
                SYNTAX_BINS + level_bins(levels, 64 * eights.count_ones() as usize)
            };
            [bits, bins].map(u64::from)
        }
    }
}

/// One in how many of the bits, and of the bins, a step coarser than a picture's quantiser `qp` is
/// taken to save. Of large levels it saves little, as they are what fine quantisers leave: a bit
/// of each in six steps, and two bins past 15.
pub(crate) fn saved(qp: u8) -> [u64; 2] {
    [if qp <= FINE { 16 } else { 8 }, 16]
}

/// The coarsest quantiser taken to leave mostly large levels.
const FINE: u8 = 13;

/// How many 256ths of its bits or bins a macroblock takes at a quantiser `steps` finer, one in
/// `saved` of them being what a step saves.
pub(crate) fn finer(steps: u8, saved: u64) -> u64 {
    (0..steps).fold(256, |times, _| times + times / (saved - 1))
}

/// How many times its modelled bits a picture may take to be a roomy one for [`held`].
const ROOMY: u64 = 3;

/// How the next macroblocks are coded.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Hold {
    /// The quantiser, or past the coarsest how thrifty to be with it
    /// ([`crate::analyse::Analyst::new`]).
    pub(crate) steps: u8,
    /// Whether there are bits to spare for raw macroblocks.
    pub(crate) raw: bool,
    /// The bits, and the bins, past which one is coded again coarser.
    pub(crate) each: [u64; 2],
}

/// How the macroblocks from `column` of `row` on are coded: at the picture's own quantiser, or
/// coarser where the ones before say that at that one the picture would take more bits than it may.
///
/// The macroblocks before are those that are done whatever the threads: each row is as far
/// behind the one above as [`crate::row::code`] lets it start, and then stays one macroblock
/// behind what it needs of it.
///
/// A picture of more bins than its bits allow is padded, so it may take no more of those either:
/// both are counted, and the one there is less room for says how coarse. But bins count only where
/// the macroblocks before have more than their bits allow, which takes a `dense` one.
pub(crate) fn held(
    picture: &Picture,
    past: Option<&Picture>,
    (row, column): (usize, usize),
    dense: bool,
) -> Hold {
    // A tenth is left for what the estimates are out by.
    let most = picture.most - picture.most / 10;
    let blocks = (picture.rows * picture.columns) as u64;
    let at = (row, column);
    let bits = Room::new(picture, past, at, Measure::Bits, most);
    let counted =
        dense.then(|| Room::new(picture, past, at, Measure::Bins, most_bins(most, blocks)));
    let padded = |bins: &Room| {
        let mut parts = bits.taken.iter().zip(bins.taken).zip(bits.count);
        parts.any(|((&bits, bins), count)| bins > most_bins(bits, count))
    };
    let bins = counted.filter(padded).unwrap_or(Room::ENDLESS);
    let raw = bits.left.saturating_sub(bits.wanted) > 2 * HOLD as u64 * u64::from(RAW_BITS);
    let [saved, saved_bins] = saved(picture.header.qp);
    let steps = bits.coarser(saved).max(bins.coarser(saved_bins));
    Hold {
        steps: picture.header.qp.saturating_add(steps).min(MAX_QP + THRIFT),
        raw,
        // Some take many times what the ones before did, and a small picture has few after them to
        // make up for one.
        each: [bits, bins].map(|room| (room.left / 8).max(ONE)),
    }
}

/// How much of what a picture may take, in bits or in bins, is left at a macroblock.
#[derive(Debug, Clone, Copy)]
struct Room {
    /// What the macroblocks before took, all and those of this row and the one above, and how
    /// many they are.
    taken: [u64; 2],
    count: [u64; 2],
    left: u64,
    /// What the macroblocks from there on would take at the picture's own quantiser.
    wanted: u64,
}

impl Room {
    /// No end of it.
    const ENDLESS: Self = Self {
        taken: [0; 2],
        count: [0; 2],
        left: u64::MAX,
        wanted: 0,
    };

    /// At `column` of `row` of `picture`, which may take `most`.
    fn new(
        picture: &Picture,
        past: Option<&Picture>,
        (row, column): (usize, usize),
        measure: Measure,
        most: u64,
    ) -> Self {
        let known = Known::new(picture, (row, column), measure);
        let [[some, fine], [taken, near]] = [known.all, known.last];
        let done = |above| done(picture, above, column) as u64;
        let count = (0..=row).map(done).sum::<u64>();
        let few = (0..=row.min(1)).map(done).sum::<u64>();
        let rest = (picture.rows * picture.columns) as u64 - count;
        // The rest goes on as those did, but takes no less than the picture before says. If it
        // says that they were the dear ones there too, the rest may be cheaper, which is believed
        // only of a picture with room to be wrong.
        let before = past.and_then(|past| Before::new(picture, past, (row, column), measure));
        let roomy = picture.most > ROOMY * picture.expected;
        let goes_on = |taken: u64, blocks: u64, then: fn(&Before) -> u64| {
            let same = taken * rest / blocks.max(1);
            let Some(before) = &before else { return same };
            let same = if roomy {
                same.min(before.rest_if(taken, then(before)))
            } else {
                same
            };
            same.max(before.rest)
        };
        Self {
            taken: [some, taken],
            count: [count, few],
            left: most.saturating_sub(some),
            wanted: goes_on(fine, count, |b| b.all).max(goes_on(near, few, |b| b.last)),
        }
    }

    /// How many steps coarser than the picture's own quantiser the rest has to be, each saving one
    /// in `saved`.
    fn coarser(self, saved: u64) -> u8 {
        let (mut wanted, mut steps) = (self.wanted, 0);
        while wanted > self.left && steps < MAX_QP + THRIFT {
            // Where a step saves less, as of noise at fine quantisers, the macroblocks coded
            // meanwhile have it go further the next time.
            wanted -= wanted / saved;
            steps += 1;
        }
        steps
    }
}

/// What the macroblocks known of at one took, and would have at their picture's own quantiser.
#[derive(Debug, Clone, Copy)]
struct Known {
    /// All of them.
    all: [u64; 2],
    /// Those of its row and the one above alone: where the picture has turned costly, the rest is
    /// taken to be so too.
    last: [u64; 2],
}

impl Known {
    /// Those known of at `column` of `row`, as [`done`] has them.
    fn new(picture: &Picture, (row, column): (usize, usize), measure: Measure) -> Self {
        let own = picture.lines.get(row);
        let own = own.map_or([0; 2], |line| line.row(measure, column));
        let above = row.checked_sub(1).and_then(|row| picture.lines.get(row));
        let known = done(picture, 1, column);
        let with = |above: Option<[u64; 2]>| {
            let ([a, b], [c, d]) = (own, above.unwrap_or_default());
            [a + c, b + d]
        };
        Self {
            all: with(above.map(|line| line.all(measure, known))),
            last: with(above.map(|line| line.row(measure, known))),
        }
    }
}

/// How many macroblocks of the row `above` rows above one are known of at its `column`.
fn done(picture: &Picture, above: usize, column: usize) -> usize {
    match above {
        0 => column,
        _ => (column.max(AHEAD - 2) + 1 + above).min(picture.columns),
    }
}

/// What the picture a row is predicted from says of the bits this one takes and where: what it
/// would have taken at its own quantiser, times what the model says of the two. A picture that
/// ran out of bits left much to mend, and where little moves the next one pays for it in the same
/// place, which may be all beyond what a row knows of its own picture.
///
/// It is known down to the last row this one waits for, whatever the threads.
#[derive(Debug)]
struct Before {
    /// Where the macroblocks known of are, and those of them in this row and the one above.
    all: u64,
    last: u64,
    /// Where the others are.
    rest: u64,
}

impl Before {
    /// At `column` of `row`, `None` without a model.
    fn new(
        picture: &Picture,
        past: &Picture,
        (row, column): (usize, usize),
        measure: Measure,
    ) -> Option<Self> {
        if picture.expected == 0 {
            return None;
        }
        let here = |bits: u64| {
            let bits = u128::from(bits) * u128::from(picture.expected);
            let bits = bits.checked_div(u128::from(past.expected))?;
            Some(u64::try_from(bits).unwrap_or(u64::MAX))
        };
        let Known {
            all: [_, all],
            last: [_, last],
        } = Known::new(past, (row, column), measure);
        let known = (row + BELOW + 1).min(picture.rows);
        let lowest = past.lines.get(known - 1);
        let [_, whole] = lowest.map_or([0; 2], |line| line.all(measure, picture.columns));
        let mut rest = whole.saturating_sub(all);
        // The rows below are taken to be as those.
        rest += whole * (picture.rows - known) as u64 / known.max(1) as u64;
        Some(Self {
            all: here(all)?,
            last: here(last)?,
            rest: here(rest)?,
        })
    }

    /// What the rest takes if it does as many times what it did as the places that took `then`
    /// and take `now`.
    fn rest_if(&self, now: u64, then: u64) -> u64 {
        let times = u128::from(self.rest) * u128::from(now.max(then));
        u64::try_from(times / u128::from(then.max(1))).unwrap_or(u64::MAX)
    }
}
