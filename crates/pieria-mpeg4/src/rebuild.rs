//! Putting a row of macroblocks together: each one's prediction from the reference frames, then its
//! coefficients scaled, transformed and added.

use pieria_mpeg2::parts::{Halves, Planes, PlanesMut, Residual, fetch, predict_macroblock, stream};

use crate::block::Level;
use crate::frame::{BATCH, Frame, Out};
use crate::headers::{Header, Layer};
use crate::parse::{Mb, Mode, Vector};
use crate::predict::{Style, Target, View, half, half_pair, quarter};

/// What rebuilding a picture's rows needs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ctx<'a> {
    pub(crate) layer: &'a Layer,
    pub(crate) header: &'a Header,
    pub(crate) mbs: &'a [Mb],
    pub(crate) levels: &'a [Level],
    /// The reference frames before and after.
    pub(crate) refs: [Option<&'a Frame>; 2],
}

/// A macroblock row being rebuilt.
#[derive(Debug)]
struct Row<'a> {
    ctx: &'a Ctx<'a>,
    at: usize,
    /// The planes of the reference frames before and after, as far as they are finished.
    refs: [Option<[View<'a>; 3]>; 2],
}

/// Rebuilds macroblock row `at` of `frame` into `out`. A large frame's macroblocks are put together
/// a batch at a time in a room the processor's nearest cache holds, and go from there past the
/// caches, which would otherwise read every line of the frame before it is written over.
pub(crate) fn row(ctx: &Ctx<'_>, at: usize, frame: &Frame, out: &mut Out<'_>) {
    let width = frame.width / 16;
    let mbs = ctx.mbs.get(at * width..(at + 1) * width);
    let mbs = mbs.unwrap_or_default();
    wait(ctx, mbs, at);
    let refs = ctx
        .refs
        .map(|f| f.map(|f| [f.view(0), f.view(1), f.view(2)]));
    let row = Row { ctx, at, refs };
    let mut residual = Residual::default();
    if !frame.large() {
        row.batch(mbs, 0, &mut residual, out);
        return;
    }
    let mut luma = [[0; BATCH * 16]; 16];
    let mut chroma = [[[0; BATCH * 8]; 8]; 2];
    for (mbs, first) in mbs.chunks(BATCH).zip((0..).step_by(BATCH)) {
        row.ahead(mbs, first);
        let [cb, cr] = &mut chroma;
        let mut room = Out {
            planes: [
                luma.as_flattened_mut(),
                cb.as_flattened_mut(),
                cr.as_flattened_mut(),
            ],
            stride: [BATCH * 16, BATCH * 8, BATCH * 8],
        };
        row.batch(mbs, first, &mut residual, &mut room);
        let ([y, to_cb, to_cr], [stride, stride_c, _]) = (&mut out.planes, out.stride);
        let past = |plane, at| <[u8]>::get_mut(plane, at..).unwrap_or_default();
        stream(&luma, past(y, first * 16), stride);
        for (from, to) in chroma.iter().zip([to_cb, to_cr]) {
            stream(from, past(to, first * 8), stride_c);
        }
    }
}

/// How many lines further down than a batch lies its reference samples are fetched ahead of time:
/// few vectors point lower.
const LOWER: usize = 8;

impl Row<'_> {
    /// Has the processor fetch the lines of the reference frames that the batch below `mbs`, whose
    /// first is `first` across, is likely to be the first to read.
    fn ahead(&self, mbs: &[Mb], first: usize) {
        for (way, planes) in self.refs.iter().enumerate() {
            if !mbs.iter().any(|m| m.from.get(way) == Some(&true)) {
                continue;
            }
            for (view, size) in planes.iter().flatten().zip([16, 8, 8]) {
                let y = (self.at + 1) * size + LOWER * size / 16;
                let from = y * view.stride + first * size;
                // Lines another thread is still to write are left alone.
                let lines = view.data.get(from..from + size * view.stride);
                fetch(lines.unwrap_or_default(), view.stride, BATCH * size);
            }
        }
    }

    /// Rebuilds the macroblocks `mbs`, the first `first` across, into `out`.
    fn batch(&self, mbs: &[Mb], first: usize, residual: &mut Residual, out: &mut Out<'_>) {
        if let [None, _] = self.refs {
            // What a stream's first picture doesn't hold is grey.
            for ((plane, stride), lines) in out.planes.iter_mut().zip(out.stride).zip([16, 8, 8]) {
                let lines = plane.get_mut(..stride * lines);
                lines.unwrap_or_default().fill(128);
            }
        }
        for (to, mb) in mbs.iter().enumerate() {
            if mb.mode == Mode::Intra {
                intra(self.ctx, mb, to, residual, out);
                continue;
            }
            self.prediction(mb, (first + to, to), out);
            if mb.counts != [0; 6] {
                inter(self.ctx, mb, to, residual, out);
            }
        }
    }

    /// Forms the prediction of `mb`, at column `col.0` of the frame and `col.1` of `out`.
    fn prediction(&self, mb: &Mb, col: (usize, usize), out: &mut Out<'_>) {
        let mut style = Style {
            down: self.ctx.header.round_down,
            average: false,
        };
        for (way, planes) in self.refs.iter().enumerate() {
            if mb.from.get(way) != Some(&true) {
                continue;
            }
            let (vectors, bottom) = (mb.vectors.get(way), mb.bottom.get(way));
            if let (Some(planes), Some(vectors), Some(&bottom)) = (planes, vectors, bottom) {
                self.one_way(mb.mode, planes, (vectors, bottom), col, style, out);
            }
            style.average = true;
        }
    }

    /// Forms the prediction from `planes`, one of the reference frames.
    #[inline(always)]
    fn one_way(
        &self,
        mode: Mode,
        planes: &[View<'_>; 3],
        (vectors, bottom): (&[Vector; 4], [bool; 2]),
        (col, to): (usize, usize),
        style: Style,
        out: &mut Out<'_>,
    ) {
        let place = (col as i32 * 16, self.at as i32 * 16, to);
        let fine = self.ctx.layer.quarter;
        match mode {
            Mode::Warp => {
                if let Some(w) = &self.ctx.header.warp {
                    w.predict(planes, (col, self.at, to), style, out);
                }
            }
            Mode::Field => fields(fine, planes, place, (vectors, bottom), style, out),
            Mode::Four => four(fine, planes, place, vectors, style, out),
            _ => {
                let [vector, ..] = vectors;
                let v = vector.map(i32::from);
                // In quarters, one that moves luma by whole samples is one in halves too.
                let in_halves = !fine || (v[0] | v[1]) & 3 == 0;
                let v = v.map(|v| if fine { v >> 1 } else { v });
                if !(in_halves && halves_inside(planes, place, (Some(v), chroma(v)), style, out)) {
                    whole(fine, planes, place, *vector, style, out);
                }
            }
        }
    }
}

/// Waits for the lines of the reference frames that row `row`, whose macroblocks are `mbs`, is
/// predicted from.
fn wait(ctx: &Ctx<'_>, mbs: &[Mb], row: usize) {
    let shift = if ctx.layer.quarter { 2 } else { 1 };
    for (way, frame) in ctx.refs.iter().enumerate() {
        let Some(frame) = frame.filter(|f| cfg!(test) || !f.finished()) else {
            continue;
        };
        let moving = mbs
            .iter()
            .filter(|m| m.mode != Mode::Intra && m.from.get(way) == Some(&true));
        let down = moving.map(|m| {
            let vectors = m
                .vectors
                .get(way)
                .map(|v| v.map(|[_, down]| i32::from(down)));
            let most = vectors.and_then(|v| v.into_iter().max()).unwrap_or(0) >> shift;
            match m.mode {
                Mode::Warp => i32::MAX / 2,
                Mode::Field => 2 * most,
                _ => most,
            }
        });
        if let Some(down) = down.max() {
            // The row's own lines, and what filters and rounded chroma vectors take past them.
            let lines = (row as i32 * 16 + 16 + 8).saturating_add(down);
            frame.wait(lines.max(1) as usize);
        }
    }
}

/// The part of plane `plane` that starts `x` samples across and `y` lines down in the
/// row, as a target of `lines` lines, each `step` of the row's apart.
pub(crate) fn target<'a>(
    out: &'a mut Out<'_>,
    plane: usize,
    (x, y): (usize, usize),
    lines: usize,
    step: usize,
) -> Target<'a> {
    let stride = out.stride.get(plane).copied().unwrap_or(0);
    Target {
        data: out
            .planes
            .get_mut(plane)
            .map(|p| &mut **p)
            .unwrap_or_default(),
        offset: y * stride + x,
        stride: stride * step,
        lines,
    }
}

/// The same part of both chroma planes, as [`target`] gives one's.
fn targets<'a>(
    out: &'a mut Out<'_>,
    (x, y): (usize, usize),
    lines: usize,
    step: usize,
) -> [Target<'a>; 2] {
    let [_, stride, _] = out.stride;
    let [_, cb, cr] = &mut out.planes;
    [cb, cr].map(|data| Target {
        data,
        offset: y * stride + x,
        stride: stride * step,
        lines,
    })
}

/// Half of a component in quarter samples, towards zero, or one in half samples as it is.
fn halves(v: [i16; 2], quarter: bool) -> [i32; 2] {
    v.map(|v| i32::from(v) / if quarter { 2 } else { 1 })
}

/// A luma vector in half samples as chroma's, in half samples of its own: quarters go to the half.
fn chroma(v: [i32; 2]) -> [i32; 2] {
    v.map(|v| (v >> 1) | (v & 1))
}

/// The chroma vector of four luma ones: their sum in sixteenths of a chroma sample, to the nearest
/// half as H.263's Table 18 rounds.
fn chroma_of_four(sum: i32) -> i32 {
    const HALVES: [u8; 16] = [0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2];
    let size = sum.abs();
    let part = HALVES.get((size % 16) as usize).copied().unwrap_or(0);
    let v = size / 16 * 2 + i32::from(part);
    if sum < 0 { -v } else { v }
}

/// The prediction of a macroblock's chroma with vector `of_chroma`, and of its luma with `vector` if
/// one is given, both in half samples, all at once, if every sample they may read is inside the
/// frame, and whether it is.
#[inline(always)]
fn halves_inside(
    [luma, cb, cr]: &[View<'_>; 3],
    (x, y, to): (i32, i32, usize),
    (vector, of_chroma): (Option<[i32; 2]>, [i32; 2]),
    style: Style,
    out: &mut Out<'_>,
) -> bool {
    let at = |(x, y): (i32, i32), [vx, vy]: [i32; 2], view: &View<'_>, size: usize| {
        let x = usize::try_from(x + (vx >> 1)).ok()?;
        let y = usize::try_from(y + (vy >> 1)).ok()?;
        let inside = x + size < view.width && y + size < view.height;
        inside.then_some(y * view.stride + x)
    };
    let from = match vector {
        None => 0,
        Some(vector) => match at((x, y), vector, luma, 16) {
            Some(from) => from,
            None => return false,
        },
    };
    let Some(from_c) = at((x / 2, y / 2), of_chroma, cb, 8) else {
        return false;
    };
    let half = |[x, y]: [i32; 2]| (x & 1 == 1, y & 1 == 1);
    let by = Halves {
        luma: vector.map(half),
        chroma: half(of_chroma),
        down: style.down,
        average: style.average,
    };
    let src = Planes {
        planes: [luma.data, cb.data, cr.data],
        at: [from, from_c],
        stride: [luma.stride, cb.stride],
    };
    let [stride, stride_c, _] = out.stride;
    let mut to = PlanesMut {
        planes: out.planes.each_mut().map(|p| &mut **p),
        at: [to * 16, to * 8],
        stride: [stride, stride_c],
    };
    predict_macroblock(&src, by, &mut to)
}

/// The prediction of a macroblock's chroma.
fn both_chroma(
    planes: &[View<'_>; 3],
    (x, y, to): (i32, i32, usize),
    vector: [i32; 2],
    style: Style,
    out: &mut Out<'_>,
) {
    if !halves_inside(planes, (x, y, to), (None, vector), style, out) {
        let [_, cb, cr] = planes;
        let [t_cb, t_cr] = &mut targets(out, (to * 8, 0), 8, 1);
        half_pair([cb, cr], (x / 2, y / 2), vector, style, [t_cb, t_cr]);
    }
}

/// The prediction of a macroblock with one vector.
fn whole(
    fine: bool,
    planes: &[View<'_>; 3],
    (x, y, to): (i32, i32, usize),
    vector: Vector,
    style: Style,
    out: &mut Out<'_>,
) {
    let [luma, ..] = planes;
    let v = vector.map(i32::from);
    let mut t = target(out, 0, (to * 16, 0), 16, 1);
    if fine {
        quarter::<16>(luma, (x, y), v, style, &mut t);
    } else {
        half::<16>(luma, (x, y), v, style, &mut t);
    }
    both_chroma(planes, (x, y, to), chroma(halves(vector, fine)), style, out);
}

/// The prediction of a macroblock with a vector for each luma block.
fn four(
    fine: bool,
    planes: &[View<'_>; 3],
    (x, y, to): (i32, i32, usize),
    vectors: &[Vector; 4],
    style: Style,
    out: &mut Out<'_>,
) {
    let [luma, ..] = planes;
    let mut sum = [0; 2];
    for (n, vector) in vectors.iter().enumerate() {
        let (i, j) = (n % 2 * 8, n / 2 * 8);
        let mut t = target(out, 0, (to * 16 + i, j), 8, 1);
        let at = (x + i as i32, y + j as i32);
        let v = vector.map(i32::from);
        if fine {
            quarter::<8>(luma, at, v, style, &mut t);
        } else {
            half::<8>(luma, at, v, style, &mut t);
        }
        let v = halves(*vector, fine);
        sum = [sum[0] + v[0], sum[1] + v[1]];
    }
    both_chroma(planes, (x, y, to), sum.map(chroma_of_four), style, out);
}

/// The prediction of a macroblock with a vector for each field, each from one of the frame's.
fn fields(
    fine: bool,
    planes: &[View<'_>; 3],
    (x, y, to): (i32, i32, usize),
    (vectors, bottom): (&[Vector; 4], [bool; 2]),
    style: Style,
    out: &mut Out<'_>,
) {
    for (field, (v, from)) in vectors.iter().zip(bottom).enumerate() {
        let at = (x, y / 2);
        let [luma, cb, cr] = planes.map(|p| p.field(from));
        if fine {
            // A field's 16 by 8 samples are two blocks, each filtered with edges of its own.
            for i in 0..2 {
                let mut t = target(out, 0, (to * 16 + i * 8, field), 8, 2);
                let at = (at.0 + i as i32 * 8, at.1);
                quarter::<8>(&luma, at, v.map(i32::from), style, &mut t);
            }
        } else {
            let mut t = target(out, 0, (to * 16, field), 8, 2);
            half::<16>(&luma, at, v.map(i32::from), style, &mut t);
        }
        // Across, half a quarter-sample component goes towards zero as elsewhere; down, it goes down.
        let [across, down] = halves(*v, fine);
        let down = if fine { i32::from(v[1]) >> 1 } else { down };
        let v = chroma([across, down]);
        let [t_cb, t_cr] = &mut targets(out, (to * 8, field), 4, 2);
        half_pair([&cb, &cr], (x / 2, y / 4), v, style, [t_cb, t_cr]);
    }
}

/// Where block `n` of `mb`, at column `col`, goes: its plane, its first sample across and line
/// down, and how many of the row's lines apart its lines are.
#[inline(always)]
fn place(mb: &Mb, col: usize, n: usize) -> (usize, (usize, usize), usize) {
    match n {
        0..4 if mb.field_blocks => (0, (col * 16 + n % 2 * 8, n / 2), 2),
        0..4 => (0, (col * 16 + n % 2 * 8, n / 2 * 8), 1),
        _ => (n - 3, (col * 8, 0), 1),
    }
}

/// Puts the blocks of `mb`, an intra macroblock at column `col`, where they go.
fn intra(ctx: &Ctx<'_>, mb: &Mb, col: usize, residual: &mut Residual, out: &mut Out<'_>) {
    let mut first = mb.first as usize;
    for (n, (&count, &dc)) in mb.counts.iter().zip(&mb.dc).enumerate() {
        let end = first + usize::from(count);
        let levels = ctx.levels.get(first..end).unwrap_or_default();
        first = end;
        let (quant, dc) = (i32::from(mb.quant), i32::from(dc));
        let (plane, at, step) = place(mb, col, n);
        let t = target(out, plane, at, 8, step);
        if let Some([weights, _]) = &ctx.layer.matrices {
            let sum = mpeg_scaled::<true>(levels, weights, quant, residual);
            residual.put([(0, dc)].into_iter());
            if (sum + dc) & 1 == 0 {
                residual.flip_last();
            }
        } else if count == 0 {
            Residual::flat(t.data, t.offset, t.stride, dc);
            continue;
        } else {
            residual.put([(0, dc)].into_iter());
            h263_scaled(levels, quant, residual);
        }
        residual.add(t.data, t.offset, t.stride, true);
    }
}

/// Adds the blocks of `mb`, at column `col`, to its prediction.
fn inter(ctx: &Ctx<'_>, mb: &Mb, col: usize, residual: &mut Residual, out: &mut Out<'_>) {
    let mut first = mb.first as usize;
    for (n, &count) in mb.counts.iter().enumerate() {
        if count == 0 {
            continue;
        }
        let end = first + usize::from(count);
        let levels = ctx.levels.get(first..end).unwrap_or_default();
        first = end;
        let quant = i32::from(mb.quant);
        if let Some([_, weights]) = &ctx.layer.matrices {
            let sum = mpeg_scaled::<false>(levels, weights, quant, residual);
            if sum & 1 == 0 {
                residual.flip_last();
            }
        } else {
            h263_scaled(levels, quant, residual);
        }
        let (plane, at, step) = place(mb, col, n);
        let t = target(out, plane, at, 8, step);
        residual.add(t.data, t.offset, t.stride, false);
    }
}

/// Scales levels as H.263 does: twice the level and one, times the quantiser, less one where that is
/// even.
#[inline]
fn h263_scaled(levels: &[Level], quant: i32, out: &mut Residual) {
    let less = i32::from(quant % 2 == 0);
    out.put(levels.iter().map(|l| {
        let v = i32::from(l.value);
        // 1 or -1, worked out: no branch foretells a sign.
        let sign = v >> 31 | 1;
        let f = quant * (2 * v + sign) - less * sign;
        (l.at, f.clamp(-2048, 2047))
    }));
}

/// Scales levels by weights as MPEG-2 does, and gives their sum.
#[inline]
fn mpeg_scaled<const INTRA: bool>(
    levels: &[Level],
    weights: &[u8; 64],
    quant: i32,
    out: &mut Residual,
) -> i32 {
    let mut sum = 0;
    out.put(levels.iter().map(|l| {
        let v = i32::from(l.value);
        let w = i32::from(weights.get(usize::from(l.at)).copied().unwrap_or(0));
        let twice = 2 * v.abs() + i32::from(!INTRA);
        let size = twice * w * quant / 16;
        let f = if v < 0 { -size } else { size }.clamp(-2048, 2047);
        sum += f;
        (l.at, f)
    }));
    sum
}
