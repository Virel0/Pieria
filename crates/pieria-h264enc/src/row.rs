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
            hold = held(picture, row, column);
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
fn held(picture: &Picture, row: usize, column: usize) -> Hold {
    let own = picture.header.qp;
    let (mut bits, mut fine, mut count) = (0, 0, 0);
    // Those of this row and the one above alone: where the picture has turned costly, the rest is
    // taken to be so too.
    let mut last = [0; 2];
    for (above, line) in picture.lines.iter().take(row + 1).rev().enumerate() {
        let done = match above {
            0 => column,
            _ => (column.max(AHEAD - 2) + 1 + above).min(picture.columns),
        };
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
    let mut wanted = (fine * rest / count.max(1)).max(near * rest / few.max(1));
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
