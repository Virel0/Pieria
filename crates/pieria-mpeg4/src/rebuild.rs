//! Putting a row of macroblocks together: each one's prediction from the reference frames, then its
//! coefficients scaled, transformed and added.

use pieria_mpeg2::parts::Residual;

use crate::block::Level;
use crate::frame::{Frame, Out};
use crate::headers::{Header, Layer};
use crate::parse::{Mb, Mode};
use crate::predict::{Style, Target, half, half_pair, quarter};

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

/// Rebuilds macroblock row `row` into `out`.
pub(crate) fn row(ctx: &Ctx<'_>, row: usize, out: &mut Out<'_>) {
    let width = (ctx.layer.sequence.coded_width() / 16) as usize;
    let mbs = ctx.mbs.get(row * width..(row + 1) * width);
    let mbs = mbs.unwrap_or_default();
    wait(ctx, mbs, row);
    let mut residual = Residual::default();
    if let [None, _] = ctx.refs {
        // What a stream's first picture doesn't hold is grey.
        for (plane, size) in out.planes.iter_mut().zip([256, 64, 64]) {
            plane.get_mut(..width * size).unwrap_or_default().fill(128);
        }
    }
    for (col, mb) in mbs.iter().enumerate() {
        if mb.mode != Mode::Intra {
            prediction(ctx, mb, (col, row), out);
        }
        blocks(ctx, mb, col, &mut residual, out);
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

/// The part of plane `plane` that starts `x` samples across and `y` lines down in the row, as a
/// target of `lines` lines, each `step` of the row's apart.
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

/// Forms the prediction of `mb`, at column `col` of row `row`.
fn prediction(ctx: &Ctx<'_>, mb: &Mb, (col, row): (usize, usize), out: &mut Out<'_>) {
    let mut average = false;
    for ((from, frame), (vectors, bottom)) in mb
        .from
        .iter()
        .zip(ctx.refs)
        .zip(mb.vectors.iter().zip(mb.bottom))
    {
        if !from {
            continue;
        }
        let style = Style {
            down: ctx.header.round_down,
            average,
        };
        average = true;
        let Some(frame) = frame else {
            continue;
        };
        let place = (col as i32 * 16, row as i32 * 16);
        match mb.mode {
            Mode::Warp => {
                if let Some(w) = &ctx.header.warp {
                    w.predict(frame, (col, row), style, out);
                }
            }
            Mode::Field => fields(ctx, frame, place, (vectors, bottom), style, out),
            _ => whole(ctx, frame, place, (vectors, mb.mode), style, out),
        }
    }
}

/// The prediction of a macroblock with one vector or four.
fn whole(
    ctx: &Ctx<'_>,
    frame: &Frame,
    (x, y): (i32, i32),
    (vectors, mode): (&[[i16; 2]; 4], Mode),
    style: Style,
    out: &mut Out<'_>,
) {
    let fine = ctx.layer.quarter;
    let luma = frame.view(0);
    let col = x as usize;
    let vector = if mode == Mode::Four {
        for (n, v) in vectors.iter().enumerate() {
            let (i, j) = (n % 2 * 8, n / 2 * 8);
            let mut t = target(out, 0, (col + i, j), 8, 1);
            let at = (x + i as i32, y + j as i32);
            let v = v.map(i32::from);
            if fine {
                quarter::<8>(&luma, at, v, style, &mut t);
            } else {
                half::<8>(&luma, at, v, style, &mut t);
            }
        }
        let mut sum = [0; 2];
        for v in vectors {
            let v = halves(*v, fine);
            sum = [sum[0] + v[0], sum[1] + v[1]];
        }
        sum.map(chroma_of_four)
    } else {
        let [v, ..] = vectors;
        let mut t = target(out, 0, (col, 0), 16, 1);
        if fine {
            quarter::<16>(&luma, (x, y), v.map(i32::from), style, &mut t);
        } else {
            half::<16>(&luma, (x, y), v.map(i32::from), style, &mut t);
        }
        chroma(halves(*v, fine))
    };
    let src = [&frame.view(1), &frame.view(2)];
    let [cb, cr] = &mut targets(out, (col / 2, 0), 8, 1);
    half_pair(src, (x / 2, y / 2), vector, style, [cb, cr]);
}

/// The prediction of a macroblock with a vector for each field, each from one of the frame's.
fn fields(
    ctx: &Ctx<'_>,
    frame: &Frame,
    (x, y): (i32, i32),
    (vectors, bottom): (&[[i16; 2]; 4], [bool; 2]),
    style: Style,
    out: &mut Out<'_>,
) {
    let fine = ctx.layer.quarter;
    let col = x as usize;
    for (field, (v, from)) in vectors.iter().zip(bottom).enumerate() {
        let at = (x, y / 2);
        let luma = frame.view(0).field(from);
        if fine {
            // A field's 16 by 8 samples are two blocks, each filtered with edges of its own.
            for i in 0..2 {
                let mut t = target(out, 0, (col + i * 8, field), 8, 2);
                let at = (at.0 + i as i32 * 8, at.1);
                quarter::<8>(&luma, at, v.map(i32::from), style, &mut t);
            }
        } else {
            let mut t = target(out, 0, (col, field), 8, 2);
            half::<16>(&luma, at, v.map(i32::from), style, &mut t);
        }
        // Across, half a quarter-sample component goes towards zero as elsewhere; down, it goes down.
        let [across, down] = halves(*v, fine);
        let down = if fine { i32::from(v[1]) >> 1 } else { down };
        let v = chroma([across, down]);
        let src = [&frame.view(1).field(from), &frame.view(2).field(from)];
        let [cb, cr] = &mut targets(out, (col / 2, field), 4, 2);
        half_pair(src, (x / 2, y / 4), v, style, [cb, cr]);
    }
}

/// Adds the blocks of `mb`, at column `col`, to its prediction, or puts them there.
fn blocks(ctx: &Ctx<'_>, mb: &Mb, col: usize, residual: &mut Residual, out: &mut Out<'_>) {
    let intra = mb.mode == Mode::Intra;
    let mut first = mb.first as usize;
    for (n, (&count, &dc)) in mb.counts.iter().zip(&mb.dc).enumerate() {
        if count == 0 && !intra {
            continue;
        }
        let end = first + usize::from(count);
        let levels = ctx.levels.get(first..end).unwrap_or_default();
        first = end;
        match &ctx.layer.matrices {
            None => {
                if intra {
                    residual.put([(0, i32::from(dc))].into_iter());
                }
                h263_scaled(levels, i32::from(mb.quant), residual);
            }
            Some([weights, _]) if intra => {
                let sum = mpeg_scaled::<true>(levels, weights, i32::from(mb.quant), residual);
                residual.put([(0, i32::from(dc))].into_iter());
                if (sum + i32::from(dc)) & 1 == 0 {
                    residual.flip_last();
                }
            }
            Some([_, weights]) => {
                let sum = mpeg_scaled::<false>(levels, weights, i32::from(mb.quant), residual);
                if sum & 1 == 0 {
                    residual.flip_last();
                }
            }
        }
        let (plane, place, step) = match n {
            0..4 if mb.field_blocks => (0, (col * 16 + n % 2 * 8, n / 2), 2),
            0..4 => (0, (col * 16 + n % 2 * 8, n / 2 * 8), 1),
            _ => (n - 3, (col * 8, 0), 1),
        };
        let t = target(out, plane, place, 8, step);
        residual.add(t.data, t.offset, t.stride, intra);
    }
}

/// Scales levels as H.263 does: twice the level and one, times the quantiser, less one where that is
/// even.
#[inline]
fn h263_scaled(levels: &[Level], quant: i32, out: &mut Residual) {
    let less = i32::from(quant % 2 == 0);
    out.put(levels.iter().map(|l| {
        let v = i32::from(l.value);
        let size = quant * (2 * v.abs() + 1) - less;
        let f = if v < 0 { -size } else { size };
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
