//! Coding one macroblock row of a picture: a task of [`crate::flow`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::analyse::{Analyst, Coded, From, NO_MODE, Near};
use crate::edge::{Bottom, Line};
use crate::intra::{Around, Edges};
use crate::mb::{Kind, Mb};
use crate::motion::{DOWN, UP};
use crate::mvpred::{self, Motion};
use crate::picture::Picture;
use crate::plane::{Strip, Window};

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

/// A row coded, before deblocking.
#[derive(Debug)]
pub(crate) struct Row {
    pub(crate) strip: Strip,
    pub(crate) mbs: Vec<Mb>,
    pub(crate) levels: Vec<i16>,
}

/// Codes macroblock row `row` of `picture`, predicting from `reference` unless it is an intra
/// picture; `window` is room to work in. `None` if `failed` is set while it waits for the row
/// above. Calls `ahead` when it is far enough along for the next row to start.
pub(crate) fn code(
    picture: &Picture,
    reference: Option<&Picture>,
    row: usize,
    window: &mut Window,
    failed: &AtomicBool,
    ahead: impl Fn(),
) -> Option<Row> {
    let columns = picture.columns;
    if let Some(reference) = reference {
        let top = 16 * row as isize;
        let reach = (
            top - UP as isize - MARGIN,
            top + 16 + DOWN as isize + MARGIN,
        );
        window.fill(reach, picture.rows, |row| reference.strip(row));
    }
    let analyst = Analyst::new(picture.header.qp);
    let mut out = Row {
        strip: picture.pool.strip(columns),
        mbs: Vec::with_capacity(columns),
        levels: Vec::with_capacity(columns * 64),
    };
    let own = picture.lines.get(row)?;
    let above = row.checked_sub(1).and_then(|r| picture.lines.get(r));
    let mut left: Option<Coded> = None;
    let (mut above_left, mut up) = (None, bottom(above, 0, failed).ok()?);
    for column in 0..columns {
        let above_right = bottom(above, column + 1, failed).ok()?;
        let near = near(left.as_ref(), [above_left, up, above_right]);
        let source = picture.source.macroblock(column, row);
        let from = reference.map(|_| From {
            window,
            x: 16 * column,
            y: 16 * row,
            width: 16 * columns,
        });
        let coded = analyst.code(&source, &near, from.as_ref(), &mut out.levels);
        let [u, v] = &coded.samples.c;
        out.strip.put(column, &coded.samples.y, [u, v]);
        out.mbs.push(coded.mb);
        own.push(&lower(&coded));
        if column + 1 == AHEAD.min(columns) {
            ahead();
        }
        (left, above_left, up) = (Some(coded), up, above_right);
    }
    Some(out)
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

/// What the row below needs of a macroblock.
fn lower(coded: &Coded) -> Bottom {
    let [.., y] = coded.samples.y;
    let [[.., u], [.., v]] = coded.samples.c;
    let [_, _, a, b] = coded.mb.mv.map(Motion::Moves);
    Bottom {
        y,
        c: [u, v],
        motion: if coded.mb.kind.intra() {
            [Motion::Intra; 2]
        } else {
            [a, b]
        },
        modes: coded.lower_modes,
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
    let first = |[a, ..]: [Motion; 2]| a;
    let second = |[_, b]: [Motion; 2]| b;
    let beside = left.map(|l| match l.mb.kind {
        Kind::INxN | Kind::I16x16 | Kind::IPcm => [Motion::Intra; 2],
        _ => {
            let [_, b, _, d] = l.mb.mv.map(Motion::Moves);
            [b, d]
        }
    });
    Near {
        luma,
        above_right: above_right.map_or([0; 8], |a| {
            a.y.first_chunk::<8>().copied().unwrap_or_default()
        }),
        chroma: [chroma(|[u, _]| u, u), chroma(|[_, v]| v, v)],
        motion: mvpred::Around {
            left: beside.unwrap_or_default(),
            above: above.map_or([Motion::Absent; 2], |a| a.motion),
            above_right: above_right.map_or(Motion::Absent, |a| first(a.motion)),
            above_left: above_left.map_or(Motion::Absent, |a| second(a.motion)),
        },
        left_modes: left.map_or([NO_MODE; 4], |l| l.right_modes),
        above_modes: above.map_or([NO_MODE; 4], |a| a.modes),
    }
}
