//! Putting a row of macroblocks together: each one's prediction from the reference frames, then its
//! coefficients scaled, transformed and added.

use pieria_mpeg2::parts::{Halves, Planes, PlanesMut, Residual, predict_macroblock};

use crate::block::Level;
use crate::frame::{Frame, Out};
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

/// Rebuilds macroblock row `at` of a frame `width` luma samples wide into `out`.
pub(crate) fn row(ctx: &Ctx<'_>, at: usize, width: usize, out: &mut Out<'_>) {
    let mbs = ctx.mbs.get(at * (width / 16)..(at + 1) * (width / 16));
    let mbs = mbs.unwrap_or_default();
    wait(ctx, mbs, at);
    let refs = ctx
        .refs
        .map(|f| f.map(|f| [f.view(0), f.view(1), f.view(2)]));
    Row { ctx, at, refs }.rebuild(mbs, out);
}

impl Row<'_> {
    /// Rebuilds the row's macroblocks `mbs` into `out`.
    fn rebuild(&self, mbs: &[Mb], out: &mut Out<'_>) {
        let residual = &mut Residual::default();
        if let [None, _] = self.refs {
            // What a stream's first picture doesn't hold is grey.
            for ((plane, stride), lines) in out.planes.iter_mut().zip(out.stride).zip([16, 8, 8]) {
                let lines = plane.get_mut(..stride * lines);
                lines.unwrap_or_default().fill(128);
            }
        }
        for (mb, col) in mbs.iter().zip(0..) {
            if mb.mode == Mode::Intra {
                intra(self.ctx, mb, col, residual, out);
                continue;
            }
            self.prediction(mb, col, out);
            if mb.counts != [0; 6] {
                inter(self.ctx, mb, col, residual, out);
            }
        }
    }

    /// Forms the prediction of `mb`, at column `col`.
    fn prediction(&self, mb: &Mb, col: usize, out: &mut Out<'_>) {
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
        col: usize,
        style: Style,
        out: &mut Out<'_>,
    ) {
        let place = (col as i32 * 16, self.at as i32 * 16);
        let fine = self.ctx.layer.quarter;
        match mode {
            Mode::Warp => {
                if let Some(w) = &self.ctx.header.warp {
                    w.predict(planes, (col, self.at), style, out);
                }
            }
            Mode::Field => fields(fine, planes, place, (vectors, bottom), style, out),
            Mode::Four => four(fine, planes, place, vectors, style, out),
            _ => {
                let [v, ..] = vectors;
                if fine || !halves_inside(planes, place, *v, style, out) {
                    whole(fine, planes, place, *v, style, out);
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

/// [`whole`] for a vector in half samples, all at once, if every sample it may read is inside the
/// frame, and whether it is.
#[inline(always)]
fn halves_inside(
    [y, cb, cr]: &[View<'_>; 3],
    place: (i32, i32),
    vector: Vector,
    style: Style,
    out: &mut Out<'_>,
) -> bool {
    let vector = vector.map(i32::from);
    let at = |(x, y): (i32, i32), [vx, vy]: [i32; 2], view: &View<'_>, size: usize| {
        let x = usize::try_from(x + (vx >> 1)).ok()?;
        let y = usize::try_from(y + (vy >> 1)).ok()?;
        let inside = x + size < view.width && y + size < view.height;
        inside.then_some(y * view.stride + x)
    };
    let of_chroma = chroma(vector);
    let Some(from) = at(place, vector, y, 16) else {
        return false;
    };
    let Some(from_c) = at((place.0 / 2, place.1 / 2), of_chroma, cb, 8) else {
        return false;
    };
    let half = |[x, y]: [i32; 2]| (x & 1 == 1, y & 1 == 1);
    let by = Halves {
        luma: half(vector),
        chroma: half(of_chroma),
        down: style.down,
        average: style.average,
    };
    let src = Planes {
        planes: [y.data, cb.data, cr.data],
        at: [from, from_c],
        stride: [y.stride, cb.stride],
    };
    let across = place.0 as usize;
    let [stride, stride_c, _] = out.stride;
    let mut to = PlanesMut {
        planes: out.planes.each_mut().map(|p| &mut **p),
        at: [across, across / 2],
        stride: [stride, stride_c],
    };
    predict_macroblock(&src, by, &mut to)
}

/// The prediction of a macroblock with one vector.
fn whole(
    fine: bool,
    planes: &[View<'_>; 3],
    (x, y): (i32, i32),
    vector: Vector,
    style: Style,
    out: &mut Out<'_>,
) {
    let [luma, cb, cr] = planes;
    let v = vector.map(i32::from);
    let mut t = target(out, 0, (x as usize, 0), 16, 1);
    if fine {
        quarter::<16>(luma, (x, y), v, style, &mut t);
    } else {
        half::<16>(luma, (x, y), v, style, &mut t);
    }
    let v = chroma(halves(vector, fine));
    let [t_cb, t_cr] = &mut targets(out, (x as usize / 2, 0), 8, 1);
    half_pair([cb, cr], (x / 2, y / 2), v, style, [t_cb, t_cr]);
}

/// The prediction of a macroblock with a vector for each luma block.
fn four(
    fine: bool,
    planes: &[View<'_>; 3],
    (x, y): (i32, i32),
    vectors: &[Vector; 4],
    style: Style,
    out: &mut Out<'_>,
) {
    let [luma, cb, cr] = planes;
    let mut sum = [0; 2];
    for (n, vector) in vectors.iter().enumerate() {
        let (i, j) = (n % 2 * 8, n / 2 * 8);
        let mut t = target(out, 0, (x as usize + i, j), 8, 1);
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
    let v = sum.map(chroma_of_four);
    let [t_cb, t_cr] = &mut targets(out, (x as usize / 2, 0), 8, 1);
    half_pair([cb, cr], (x / 2, y / 2), v, style, [t_cb, t_cr]);
}

/// The prediction of a macroblock with a vector for each field, each from one of the frame's.
fn fields(
    fine: bool,
    planes: &[View<'_>; 3],
    (x, y): (i32, i32),
    (vectors, bottom): (&[Vector; 4], [bool; 2]),
    style: Style,
    out: &mut Out<'_>,
) {
    let col = x as usize;
    for (field, (v, from)) in vectors.iter().zip(bottom).enumerate() {
        let at = (x, y / 2);
        let [luma, cb, cr] = planes.map(|p| p.field(from));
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
        let [t_cb, t_cr] = &mut targets(out, (col / 2, field), 4, 2);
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
