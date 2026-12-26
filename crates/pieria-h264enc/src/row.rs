//! Coding one macroblock row of a picture: a task of [`crate::flow`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::analyse::{Analyst, Coded, From, NO_MODE, Near, RAW_BITS};
use crate::blocks::level_bits;
use crate::cost::THRIFT;
use crate::edge::{Bottom, Line};
use crate::intra::{Around, Edges};
use crate::mb::{BOTH, Kind, Mb, PAST, Vector};
use crate::motion::{DOWN, UP};
use crate::mvpred;
use crate::picture::{Picture, References};
use crate::plane::{Strip, Window};
use crate::tables::MAX_QP;

/// Luma lines a prediction may take above and below what its whole vector points at, and the
/// chroma's as much: three above for the 6-tap filter, four below for it and the search.
const MARGIN: isize = 4;

/// Rows of the reference picture below its own that a row waits for: enough that the lines its
/// vectors reach are final. Strip `r` holds them up to `16 r + 11`.
pub(crate) const BELOW: usize = 3;
const _: () = assert!(16 + DOWN as isize + MARGIN <= 16 * BELOW as isize + 12);

/// Macroblocks a row has done when the next one may start: a few, so that the two don't wait
/// for each other at every one.
pub(crate) const AHEAD: usize = 8;

/// How many macroblocks are coded between looks at how many bits the picture takes, fewer in
/// pictures less than four times as wide.
const HOLD: usize = 8;

/// The bits any macroblock may take, whatever is left for its picture.
const ONE: u64 = 16;

/// A row coded, before deblocking.
#[derive(Debug)]
pub(crate) struct Row {
    pub(crate) strip: Strip,
    pub(crate) mbs: Vec<Mb>,
    pub(crate) levels: Vec<i16>,
}

/// Codes macroblock row `row` of `picture`, predicting from `references`: none for an intra
/// picture, the one before for a P picture, and the one after too for a B picture. `None` if
/// `failed` is set while it waits for the row above. Calls `ahead` when it is far enough along
/// for the next row to start.
pub(crate) fn code(
    picture: &Picture,
    references: &References,
    row: usize,
    failed: &AtomicBool,
    ahead: impl Fn(),
) -> Option<Row> {
    let columns = picture.columns;
    let top = 16 * row as isize;
    let reach = (
        top - UP as isize - MARGIN,
        top + 16 + DOWN as isize + MARGIN,
    );
    let [past, after] = references.each_ref().map(|reference| {
        let reference = reference.as_deref()?;
        Some(Window::new(reach, picture.rows, |r| reference.strip(r)))
    });
    let past_picture = references[0].as_deref();
    let vectors = picture.look.vectors(row);
    let still = references[1].as_ref().and_then(|r| r.still(row));
    let mut analyst = Analyst::new(picture.header.qp);
    let mut hold = Hold::default();
    let mut out = Row {
        strip: picture.pool.strip(columns),
        mbs: Vec::with_capacity(columns),
        levels: Vec::with_capacity(columns * 64),
    };
    let own = picture.lines.get(row)?;
    let above = row.checked_sub(1).and_then(|r| picture.lines.get(r));
    let mut left: Option<Coded> = None;
    let mut bits = [0; 2];
    let (mut above_left, mut up) = (None, bottom(above, 0, failed).ok()?);
    for column in 0..columns {
        let above_right = bottom(above, column + 1, failed).ok()?;
        let mut near = near(left.as_ref(), [above_left, up, above_right]);
        let still = still.and_then(|s| s.get(column));
        near.still = still.copied().unwrap_or(0);
        near.seen = seen(vectors.get(column), picture.distance);
        let source = picture.source.macroblock(column, row);
        let from = past.as_ref().map(|past| From {
            windows: [past, after.as_ref().unwrap_or(past)],
            lists: if after.is_some() { BOTH } else { PAST },
            x: 16 * column,
            y: 16 * row,
            width: 16 * columns,
        });
        if column.is_multiple_of(HOLD.min(columns.div_ceil(8))) {
            hold = held(picture, past_picture, row, column);
            if hold.steps != analyst.steps() {
                analyst = Analyst::new(hold.steps);
            }
        }
        let start = out.levels.len();
        let (coded, some) = loop {
            let coded = analyst.code(&source, &near, from.as_ref(), &mut out.levels);
            let some = estimate(&coded.mb, out.levels.get(start..).unwrap_or_default());
            let raw = coded.mb.kind == Kind::IPcm && !hold.raw;
            let steps = analyst.steps();
            if !(raw || some > hold.each) || steps == MAX_QP + THRIFT {
                break (coded, some);
            }
            out.levels.truncate(start);
            analyst = Analyst::new((steps + 6).min(MAX_QP + THRIFT));
        };
        let [u, v] = &coded.samples.c;
        out.strip.put(column, &coded.samples.y, [u, v]);
        out.mbs.push(coded.mb);
        let finer = finer(analyst.steps().saturating_sub(picture.header.qp));
        for (sum, some) in bits.iter_mut().zip([some, (some * finer) >> 8]) {
            *sum = u32::try_from(some).map_or(u32::MAX, |some| sum.saturating_add(some));
        }
        own.push(&lower(&coded, bits));
        if column + 1 == AHEAD.min(columns) {
            ahead();
        }
        (left, above_left, up) = (Some(coded), up, above_right);
    }
    Some(out)
}

/// The vectors to the pictures `distance` before and after that a macroblock has if it goes on
/// moving as `vector` says it did from the picture before it, at half size.
fn seen(vector: Option<&Vector>, [before, after]: [i16; 2]) -> [Vector; 2] {
    let vector = vector.copied().unwrap_or_default();
    // Halves of a sample there are eight quarters here. A search holds them to its reach.
    [before, -after].map(|times| vector.map(|v| v.saturating_mul(8).saturating_mul(times)))
}

/// The job failed, so what a row waits for may never come.
struct Failed;

/// The bottom of macroblock `column` of the row above, once it is done; `None` where there is
/// no such macroblock.
fn bottom(
    above: Option<&Line>,
    column: usize,
    failed: &AtomicBool,
) -> Result<Option<Bottom>, Failed> {
    let Some(above) = above.filter(|a| column < a.columns()) else {
        return Ok(None);
    };
    let mut tries = 0u32;
    while above.done() <= column {
        if failed.load(Ordering::Relaxed) {
            return Err(Failed);
        }
        // The row above is being coded by a running thread, which is a few microseconds from
        // its next macroblock unless the system has taken its processor.
        match tries {
            0..200 => std::hint::spin_loop(),
            200..1_000 => std::thread::yield_now(),
            _ => std::thread::sleep(Duration::from_micros(50)),
        }
        tries = tries.saturating_add(1);
    }
    Ok(above.get(column))
}

/// About how many bits a macroblock with these `levels` takes.
fn estimate(mb: &Mb, levels: &[i16]) -> u64 {
    match mb.kind {
        Kind::Skip => 1,
        Kind::IPcm => u64::from(RAW_BITS),
        _ => 8 + u64::from(level_bits(levels, 16)),
    }
}

/// How many 256ths of its bits a macroblock takes at a quantiser `steps` finer, by the rule of
/// [`held`].
fn finer(steps: u8) -> u64 {
    (0..steps).fold(256, |times, _| times + times / 7)
}

/// How many times its modelled bits a picture may take to be a roomy one for [`held`].
const ROOMY: u64 = 3;

/// How the next macroblocks are coded.
#[derive(Debug, Clone, Copy, Default)]
struct Hold {
    /// The quantiser, or past the coarsest how thrifty to be with it ([`Analyst::new`]).
    steps: u8,
    /// Whether there are bits to spare for raw macroblocks.
    raw: bool,
    /// The bits past which one is coded again coarser.
    each: u64,
}

/// How the macroblocks from `column` of `row` on are coded: at the picture's own quantiser, or
/// coarser where the ones before say that at that one the picture would take more bits than it may.
///
/// The macroblocks before are those that are done whatever the threads: each row is as far
/// behind the one above as [`code`] lets it start, and then stays one macroblock behind what
/// it needs of it.
fn held(picture: &Picture, past: Option<&Picture>, row: usize, column: usize) -> Hold {
    let own = picture.header.qp;
    let (mut bits, mut fine, mut count) = (0, 0, 0);
    // Those of this row and the one above alone: where the picture has turned costly, the rest is
    // taken to be so too.
    let mut last = [0; 2];
    for (above, line) in picture.lines.iter().take(row + 1).rev().enumerate() {
        let done = done(picture, above, column);
        let [taken, at_own] = line.bits(done).map(u64::from);
        (bits, fine, count) = (bits + taken, fine + at_own, count + done as u64);
        if above < 2 {
            last = [fine, count];
        }
    }
    let rest = (picture.rows * picture.columns) as u64 - count;
    // A tenth is left for what the estimates are out by.
    let room = (picture.most - picture.most / 10).saturating_sub(bits);
    let [near, few] = last;
    // The rest goes on as those did, but takes no less than the picture before says. If it says
    // that they were the dear ones there too, the rest may be cheaper, which is believed only of a
    // picture with room to be wrong.
    let before = past.and_then(|past| Before::new(picture, past, row, column));
    let roomy = picture.most > ROOMY * picture.expected;
    let goes_on = |bits: u64, of: u64, then: fn(&Before) -> u64| {
        let same = bits * rest / of.max(1);
        let Some(before) = &before else { return same };
        let same = if roomy {
            same.min(before.rest_if(bits, then(before)))
        } else {
            same
        };
        same.max(before.rest)
    };
    let mut wanted = goes_on(fine, count, |b| b.all).max(goes_on(near, few, |b| b.last));
    let raw = room.saturating_sub(wanted) > 2 * HOLD as u64 * u64::from(RAW_BITS);
    let mut steps = own;
    while wanted > room && steps < MAX_QP + THRIFT {
        // A step of the quantiser takes about an eighth of the bits. Where it takes less, as of
        // noise at fine ones, the macroblocks coded meanwhile have it go further the next time.
        wanted -= wanted / 8;
        steps += 1;
    }
    // Some take many times what the ones before did, and a small picture has few after them to make
    // up for one.
    let each = (room / 8).max(ONE);
    Hold { steps, raw, each }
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
    /// At `column` of `row`; `None` without a model.
    fn new(picture: &Picture, past: &Picture, row: usize, column: usize) -> Option<Self> {
        if picture.expected == 0 {
            return None;
        }
        let of = |bits: u64| {
            let bits = u128::from(bits) * u128::from(picture.expected);
            let bits = bits.checked_div(u128::from(past.expected))?;
            Some(u64::try_from(bits).unwrap_or(u64::MAX))
        };
        let (mut all, mut last, mut rest, mut whole) = (0, 0, 0, 0);
        let known = (row + BELOW + 1).min(picture.rows);
        for (n, line) in past.lines.iter().take(known).enumerate() {
            let above = row.checked_sub(n);
            let done = above.map_or(0, |above| done(picture, above, column));
            let [[_, own], [_, seen]] =
                [picture.columns, done].map(|n| line.bits(n).map(u64::from));
            (all, rest, whole) = (all + seen, rest + own - seen, whole + own);
            if above.is_some_and(|above| above < 2) {
                last += seen;
            }
        }
        // The rows below are taken to be as those.
        rest += whole * (picture.rows - known) as u64 / known.max(1) as u64;
        Some(Self {
            all: of(all)?,
            last: of(last)?,
            rest: of(rest)?,
        })
    }

    /// What the rest takes if it does as many times what it did as the places that took `then`
    /// and take `now`.
    fn rest_if(&self, now: u64, then: u64) -> u64 {
        let times = u128::from(self.rest) * u128::from(now.max(then));
        u64::try_from(times / u128::from(then.max(1))).unwrap_or(u64::MAX)
    }
}

/// What the row below needs of a macroblock.
fn lower(coded: &Coded, bits: [u32; 2]) -> Bottom {
    let [.., y] = coded.samples.y;
    let [[.., u], [.., v]] = coded.samples.c;
    Bottom {
        y,
        c: [u, v],
        motion: coded.motion().map(|[_, _, a, b]| [a, b]),
        modes: coded.lower_modes,
        direct: coded.direct,
        bits,
    }
}

/// What a macroblock is coded beside, from the one to its left and the ones above left, above
/// and above right, as far as they are there.
fn near(left: Option<&Coded>, [above_left, above, above_right]: [Option<Bottom>; 3]) -> Near {
    let edges = Edges {
        left: left.is_some(),
        top: above.is_some(),
        top_right: above_right.is_some(),
        top_left: above_left.is_some(),
    };
    let last = |line: &[u8]| line.last().copied().unwrap_or(0);
    let luma = Around {
        top: above.map_or([0; 16], |a| a.y),
        left: left.map_or([0; 16], |l| l.samples.y.map(|line| last(&line))),
        corner: above_left.map_or(0, |a| last(&a.y)),
        edges,
    };
    let chroma = |of: fn([[u8; 8]; 2]) -> [u8; 8], samples: Option<&[[u8; 8]; 8]>| Around {
        top: above.map_or([0; 8], |a| of(a.c)),
        left: samples.map_or([0; 8], |s| s.map(|line| last(&line))),
        corner: above_left.map_or(0, |a| last(&of(a.c))),
        edges,
    };
    let [u, v] = match left {
        Some(l) => l.samples.c.each_ref().map(Some),
        None => [None; 2],
    };
    let around = |list: usize| {
        let of = |b: Option<Bottom>| {
            let motion = b.and_then(|b| b.motion.get(list).copied());
            motion.unwrap_or_default()
        };
        let beside = left.and_then(|l| l.motion().get(list).copied());
        let ([_, b, _, d], [above_right, _]) = (beside.unwrap_or_default(), of(above_right));
        mvpred::Around {
            left: [b, d],
            above: of(above),
            above_right,
            above_left: of(above_left)[1],
        }
    };
    Near {
        luma,
        above_right: above_right.map_or([0; 8], |a| {
            a.y.first_chunk::<8>().copied().unwrap_or_default()
        }),
        chroma: [chroma(|[u, _]| u, u), chroma(|[_, v]| v, v)],
        motion: [around(0), around(1)],
        still: 0,
        seen: [[0; 2]; 2],
        direct: [left.and_then(|l| l.direct), above.and_then(|a| a.direct)],
        left_modes: left.map_or([NO_MODE; 4], |l| l.right_modes),
        above_modes: above.map_or([NO_MODE; 4], |a| a.modes),
    }
}
