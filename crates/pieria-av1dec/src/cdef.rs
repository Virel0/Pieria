//! CDEF (7.15): each 8x8 block's direction found from its luma, and its samples filtered
//! along that direction and across it, by the strengths its 64x64 block chose.
//!
//! The frame is filtered in place, a line of 8x8 blocks after another. The filter reads the
//! frame as it was before CDEF, two samples past a block each way, so the blocks that lie 64
//! samples across are copied before they are filtered, with the two rows above and below them
//! and two samples either side ([`Window`]). By then the line above has changed, whose last
//! two rows are kept before it is filtered.

use pieria_core::{Error, Limits};

use crate::frame::{FrameCtx, Mi};
use crate::picture::{Either, Picture};
use crate::plane::{Cell, Grid, Plane, Sample};
use crate::simd::cdef::{
    self, ABSENT, Block, Out, REACH, ROWS, SIDE, Taps, Window, costs, cross_bytes, filter,
    filter_bytes_among, filter_bytes_at, filter_bytes_of_two, picked,
};
use crate::tools::{Tool, Tools};
use crate::util::at;

mod before;
mod strengths;

use before::{Part, load};
use strengths::{Ready, Steps, chosen, steps, strengths, taps};
#[cfg(test)]
use strengths::{Strengths, fall};

/// The CDEF direction process: `yDir` and `var` of an 8x8 luma block of `samples`.
fn direction_of<T: Sample>(samples: &[[T; 8]; 8], depth: u32) -> (usize, i32) {
    let mut rows = [[0i16; 8]; 8];
    let all = rows.as_flattened_mut().iter_mut();
    for (to, &s) in all.zip(samples.as_flattened()) {
        *to = (Into::<u16>::into(s) >> (depth - 8)) as i16 - 128;
    }
    picked(&costs(&rows))
}

/// [`direction_of`] the 8x8 luma block at (`x0`, `y0`).
#[cfg(test)]
pub(crate) fn direction<T: Sample>(
    luma: &Plane<T>,
    x0: usize,
    y0: usize,
    depth: u32,
) -> (usize, i32) {
    let mut samples = [[T::default(); 8]; 8];
    let lines = luma
        .from(x0, y0)
        .map(|(lines, stride)| lines.chunks(stride));
    for (to, line) in samples.iter_mut().zip(lines.into_iter().flatten()) {
        if let Some(line) = line.first_chunk() {
            *to = *line;
        }
    }
    direction_of(&samples, depth)
}

/// The 8x8 block whose first sample is `x` across the first block's row of `window`.
#[inline(always)]
fn block_of<T: Sample>(window: &Window<T>, x: usize) -> [[T; 8]; 8] {
    let mut samples = [[T::default(); 8]; 8];
    for (to, from) in samples.iter_mut().zip(window.iter().skip(REACH)) {
        if let Some(from) = from.get(x..).and_then(|from| from.first_chunk::<8>()) {
            *to = from.map(T::held);
        }
    }
    samples
}

/// The samples there are around a window's first block, if it is one of `part`'s that has some
/// of the frame `inside` says where: 255 in the place of each, 0 in every other.
fn around(part: &Part, inside: [bool; 4]) -> Window<u8> {
    let [w, h] = part.block;
    let [left, right, up, down] = inside.map(|inside| if inside { REACH } else { 0 });
    let mut there = [[0; SIDE]; ROWS];
    for row in there.iter_mut().take(REACH + h + down).skip(REACH - up) {
        let row = row.iter_mut().take(REACH + w + right);
        row.skip(REACH - left).for_each(|there| *there = 255);
    }
    there
}

/// Runs `$filter::<W, PRI, SEC>` for a block `$w` samples wide by the taps `$pri` and `$sec`,
/// whose strengths aren't both 0.
macro_rules! by_kind {
    ($filter:ident, $w:expr, $pri:expr, $sec:expr, $($arg:expr),*) => {
        match ($w, $pri.strength != 0, $sec.strength != 0) {
            (8, true, true) => $filter::<8, true, true>($($arg),*),
            (8, true, false) => $filter::<8, true, false>($($arg),*),
            (8, false, _) => $filter::<8, false, true>($($arg),*),
            (_, true, true) => $filter::<4, true, true>($($arg),*),
            (_, true, false) => $filter::<4, true, false>($($arg),*),
            _ => $filter::<4, false, true>($($arg),*),
        }
    };
}

/// The lines of 8x8 blocks of 64 rows. The frame's rows are filtered in steps that end a line
/// before a multiple of them (`decoder/filters.rs`).
pub(crate) const LINES: usize = 8;

/// Filters the block of `plane` whose first sample is `x` across the line `part`, and `col`
/// across the first block's row of `window`, by the taps `pri` and `sec`, whose strengths
/// aren't both 0.
#[inline(never)]
fn block<T: Sample>(
    window: &Window<T>,
    plane: &mut Plane<T>,
    part: &Part,
    [x, col]: [usize; 2],
    (pri, sec): &(Taps<1>, Taps<2>),
) {
    let ([w, h], y) = (part.block, part.y);
    let inside = inside(part, x);
    let whole = inside == [true; 4];
    let across = w.min(plane.width.saturating_sub(x));
    let Some((rows, pitch)) = plane.rest_mut(x, y) else {
        return;
    };
    let either = (T::window(window), T::either_mut(&mut *rows));
    if let ((Either::Bytes(window), Either::Bytes(rows)), true) = (either, across == w) {
        let out = &mut Out { rows, pitch };
        if whole {
            by_kind!(filter_bytes_at, w, pri, sec, window, col, h, pri, sec, out);
        } else {
            let there = &around(part, inside);
            by_kind!(
                filter_bytes_among,
                w,
                pri,
                sec,
                window,
                there,
                col,
                h,
                pri,
                sec,
                out
            );
        }
        return;
    }
    let mut lines;
    let from = if let (Either::Words(window), true) = (T::window(window), whole) {
        window
    } else {
        // The samples past the frame's blocks are absent.
        lines = [[ABSENT; SIDE]; ROWS];
        let [left, right, up, down] = inside.map(|inside| if inside { REACH } else { 0 });
        let rows = lines.iter_mut().zip(window).take(REACH + h + down);
        for (to, from) in rows.skip(REACH - up) {
            let to = to.iter_mut().zip(from).take(col + w + right);
            to.skip(col - left)
                .for_each(|(to, &s)| *to = s.held().into());
        }
        &lines
    };
    let block = Block {
        lines: from.as_flattened(),
        stride: SIDE,
        from: REACH * SIDE + col,
        height: h,
    };
    let mut out = [[0; 8]; 8];
    by_kind!(filter, w, pri, sec, &block, pri, sec, &mut out);
    let mut to = Out { rows, pitch };
    for (i, out) in out.iter().enumerate().take(h) {
        // A whole row of the block goes out in one piece.
        let row = out.map(|v| T::narrow(v as i16));
        match (across, row.first_chunk::<4>()) {
            (8, _) => to.put(i, row),
            (4, Some(row)) => to.put(i, *row),
            _ => {
                let Some(to) = to.rows.get_mut(i * pitch..i * pitch + across) else {
                    break;
                };
                to.iter_mut().zip(row).for_each(|(to, v)| *to = v);
            }
        }
    }
}

/// Whether the block of `part` whose first sample is `x` across has samples of the frame on
/// its left, on its right, above it and below it.
#[inline(always)]
fn inside(part: &Part, x: usize) -> [bool; 4] {
    let ([w, h], [width, height], y) = (part.block, part.size, part.y);
    [x > 0, x + w < width, y > 0, y + h < height]
}

/// What CDEF keeps from one line of blocks to the next.
#[derive(Debug, Default)]
pub(crate) struct Cdef<T> {
    /// Of each plane, the last two rows of the line kept, before CDEF, and room for those of
    /// the next.
    kept: [[Vec<T>; 2]; 3],
    /// Of each plane, a window for the 64 luma samples across being filtered and one for
    /// those after them.
    before: [Vec<Window<T>>; 3],
    /// Which of the eight blocks of every 64 luma samples across are filtered in the line.
    marks: Vec<u8>,
    steps: Steps,
    /// The taps of the blocks that chose each `cdef_idx`.
    ready: Vec<Ready>,
    /// The line kept, if any.
    line: Option<usize>,
}

impl<T: Sample> Cdef<T> {
    /// What CDEF needs for the frame `f` describes.
    pub(crate) fn new(f: &FrameCtx<'_>, limits: &Limits) -> Result<Self, Error> {
        let mut cdef = Self {
            steps: steps(),
            ..Self::default()
        };
        cdef.ready = (0..8).map(|idx| Ready::new(f, &cdef.steps, idx)).collect();
        let windows = f.mi_cols.div_ceil(16);
        limits.allocation(windows as u64, 0)?;
        cdef.marks = vec![0; windows];
        let all = cdef.kept.iter_mut().zip(&mut cdef.before).enumerate();
        for (plane, (kept, before)) in all.take(f.num_planes) {
            let len = REACH * ((f.mi_cols * 4) >> f.sub(plane).0);
            limits.allocation((len * size_of::<T>()) as u64, 0)?;
            *kept = [vec![T::default(); len], vec![T::default(); len]];
            *before = vec![[[T::default(); SIDE]; ROWS]; 2];
        }
        Ok(cdef)
    }

    /// Marks the blocks of the line from row `r` of 4x4 blocks that are filtered: those whose
    /// 64x64 block read a `cdef_idx` and that weren't skipped whole. Whether any is.
    fn mark(&mut self, f: &FrameCtx<'_>, mi: &Grid<Mi>, cdef_idx: &Grid<i8>, r: usize) -> bool {
        self.marks.fill(0);
        let kept = mi.kept();
        // Whether the block a cell belongs to was skipped: most cells are of the same block as
        // the one before, which is asked once.
        let first = Cell::default();
        let (mut last, mut skipped) = (first, kept.get(&first).skip);
        let mut skip = |cell: &Cell| {
            if !cell.is_with(&last) {
                (last, skipped) = (*cell, kept.get(cell).skip);
            }
            skipped
        };
        let row = |r: usize| mi.row(r).get(..f.mi_cols).unwrap_or_default().chunks(16);
        let pairs = row(r).zip(row(r + 1));
        let mut any = false;
        for (i, (mark, (above, below))) in self.marks.iter_mut().zip(pairs).enumerate() {
            if cdef_idx.get(i, r / 16) < 0 {
                continue;
            }
            let blocks = above.chunks(2).zip(below.chunks(2));
            for (b, (above, below)) in blocks.enumerate() {
                *mark |= u8::from(!above.iter().chain(below).all(&mut skip)) << b;
            }
            any |= *mark != 0;
        }
        any
    }

    /// The CDEF process for line `line` of 8x8 blocks: those whose 64x64 block read a
    /// `cdef_idx` are filtered in `picture`. The lines of a frame come in order.
    pub(crate) fn line(
        &mut self,
        f: &FrameCtx<'_>,
        mi: &Grid<Mi>,
        cdef_idx: &Grid<i8>,
        picture: &mut Picture<T>,
        line: usize,
        tools: &mut Tools,
    ) {
        let r = line * 2;
        // The last line of a step is kept even so: loop restoration changes its rows in place
        // before the next line reads the two last of them.
        if !self.mark(f, mi, cdef_idx, r) && line % LINES != LINES - 2 {
            return;
        }
        // The rows above: if that line wasn't kept, it wasn't filtered and they are in the
        // plane still.
        let kept = line > 0 && self.line == Some(line - 1);
        self.line = Some(line);
        let parts = [0, 1, 2].map(|i| {
            let (sub_x, sub_y) = f.sub(i);
            let h = 8 >> sub_y;
            Part {
                block: [8 >> sub_x, h],
                y: line * h,
                size: [(f.mi_cols * 4) >> sub_x, (f.mi_rows * 4) >> sub_y],
            }
        });
        let all = picture.planes.iter().zip(&mut self.kept).zip(&parts);
        for ((plane, [_, last]), part) in all.take(f.num_planes) {
            let ([_, h], [width, _]) = (part.block, part.size);
            for (i, to) in last.chunks_exact_mut(width.max(1)).enumerate() {
                let row = plane.row(0, part.y + h - REACH + i, width);
                to.iter_mut().zip(row).for_each(|(to, &s)| *to = s);
            }
        }
        // A window is filled before the blocks of the one before it change its first samples.
        for i in 0..=self.marks.len() {
            let planes = self.before.iter_mut().zip(&picture.planes);
            for (((before, plane), [above, _]), part) in planes.zip(&self.kept).zip(&parts) {
                let (above, marks) = (kept.then_some(&above[..]), at(&self.marks, i));
                let (Some(window), [w, _], 1..) = (before.get_mut(i % 2), part.block, marks) else {
                    continue;
                };
                if w == 8 {
                    load::<T, SIDE, { SIDE / 5 }>(window, plane, above, part, (i * 64, marks));
                } else {
                    let at = (i * 32, marks);
                    load::<T, { SIDE / 2 }, { SIDE / 10 }>(window, plane, above, part, at);
                }
            }
            let Some(i) = i.checked_sub(1) else { continue };
            let idx = usize::try_from(cdef_idx.get(i, r / 16));
            if let (Ok(idx), marks @ 1..) = (idx, at(&self.marks, i)) {
                self.window(f, picture, &parts, [i, idx], marks, tools);
            }
        }
        for [above, last] in &mut self.kept {
            std::mem::swap(above, last);
        }
    }

    /// Filters the blocks `marks` of window `i` of the line `parts`, whose 64x64 block read
    /// `idx`.
    fn window(
        &self,
        f: &FrameCtx<'_>,
        picture: &mut Picture<T>,
        parts: &[Part; 3],
        [i, idx]: [usize; 2],
        marks: u8,
        tools: &mut Tools,
    ) {
        let Some(ready) = self.ready.get(idx) else {
            return;
        };
        let [Some(luma), ..] = self.before.each_ref().map(|before| before.get(i % 2)) else {
            return;
        };
        let together = self.together(f, picture, at_part(parts, 0), [i, idx], marks);
        for b in (0..8).filter(|b| marks >> b & 1 != 0) {
            tools.hit(Tool::Cdef);
            // The direction and the variance only matter to a primary strength.
            let found = match T::window(luma) {
                _ if !ready.asks() => (0, 0),
                Either::Bytes(luma) => cdef::direction(luma, REACH + b * 8),
                Either::Words(luma) => direction_of(&block_of(luma, REACH + b * 8), f.bit_depth),
            };
            let [luma, chroma] = ready.of(&self.steps, found);
            let first = usize::from(together >> b & 1);
            for (taps, planes) in [(luma, first..1), (chroma, 1..f.num_planes)] {
                let Some(taps) = taps else {
                    continue;
                };
                let part = at_part(parts, planes.start);
                let at = [(i * 8 + b) * part.block[0], REACH + b * part.block[0]];
                if planes.len() == 2 && self.both(picture, i, &part, at, &taps) {
                    continue;
                }
                for plane in planes {
                    let window = self.before.get(plane).and_then(|before| before.get(i % 2));
                    let to = picture.planes.get_mut(plane);
                    if let (Some(window), Some(to)) = (window, to) {
                        block(window, to, &part, at, &taps);
                    }
                }
            }
        }
    }
}

impl<T: Sample> Cdef<T> {
    /// [`block`] for a block of each chroma plane at once, from window `i`, where they are
    /// bytes and not at the frame's edges. Says whether it was.
    #[inline(always)]
    fn both(
        &self,
        picture: &mut Picture<T>,
        i: usize,
        part: &Part,
        [x, col]: [usize; 2],
        (pri, sec): &(Taps<1>, Taps<2>),
    ) -> bool {
        let [w, h] = part.block;
        let [_, u, v] = &mut picture.planes;
        if inside(part, x) != [true; 4] || x + w > u.width.min(v.width) {
            return false;
        }
        let [_, before @ ..] = &self.before;
        let [Some(first), Some(second)] = before.each_ref().map(|before| before.get(i % 2)) else {
            return false;
        };
        let (Either::Bytes(first), Either::Bytes(second)) = (T::window(first), T::window(second))
        else {
            return false;
        };
        let [Some(u), Some(v)] = [u, v].map(|plane| bytes(plane, x, part.y)) else {
            return false;
        };
        let (mut u, mut v) = (u, v);
        let (windows, out) = ([first, second], [&mut u, &mut v]);
        by_kind!(
            filter_bytes_of_two,
            w,
            pri,
            sec,
            windows,
            col,
            h,
            pri,
            sec,
            out
        );
        true
    }

    /// Filters at once the luma blocks `marks` of window `i` of the line `part`, whose 64x64
    /// block read `idx`, where they are bytes filtered by a secondary strength alone, but for
    /// those at the frame's edges. Which blocks it filtered.
    fn together(
        &self,
        f: &FrameCtx<'_>,
        picture: &mut Picture<T>,
        part: Part,
        [i, idx]: [usize; 2],
        marks: u8,
    ) -> u8 {
        let chosen = chosen(f, idx);
        let ([[y_pri, _], _], [width, height]) = (chosen, part.size);
        let [luma, _] = strengths(f, chosen, (0, 0));
        let [Some(window), ..] = self.before.each_ref().map(|before| before.get(i % 2)) else {
            return 0;
        };
        let (Either::Bytes(window), [Some(plane), ..]) =
            (T::window(window), picture.planes.each_mut().map(Some))
        else {
            return 0;
        };
        if y_pri != 0 || luma.sec == 0 || part.y == 0 || part.y + 8 >= height {
            return 0;
        }
        // The blocks with samples of the frame either side of them, all of them in the plane.
        let inside = |b: &usize| {
            let x = (i * 8 + b) * 8;
            x > 0 && x + 8 < width && x + 8 <= plane.width
        };
        let marks = (0..8).filter(inside).fold(0, |all, b| all | marks & 1 << b);
        let Some((Either::Bytes(rows), pitch)) = plane
            .rest_mut(i * 64, part.y)
            .map(|(rows, pitch)| (T::either_mut(rows), pitch))
        else {
            return 0;
        };
        let (_, sec) = taps(&self.steps, luma);
        cross_bytes(window, marks, &sec, &mut Out { rows, pitch });
        marks
    }
}

/// The samples of `plane` from (`x`, `y`) on, to write, if they are bytes.
#[inline(always)]
fn bytes<T: Sample>(plane: &mut Plane<T>, x: usize, y: usize) -> Option<Out<'_, u8>> {
    let (rows, pitch) = plane.rest_mut(x, y)?;
    match T::either_mut(rows) {
        Either::Bytes(rows) => Some(Out { rows, pitch }),
        Either::Words(_) => None,
    }
}

/// Part `plane` of `parts`.
#[inline(always)]
fn at_part(parts: &[Part; 3], plane: usize) -> Part {
    let [first, second, third] = *parts;
    match plane {
        0 => first,
        1 => second,
        _ => third,
    }
}

#[cfg(test)]
use by_the_book::constrain;

#[cfg(test)]
mod by_the_book;
#[cfg(test)]
mod tests;
