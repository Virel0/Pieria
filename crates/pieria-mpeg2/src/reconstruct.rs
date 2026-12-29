//! Putting a macroblock together: its prediction from the reference frames as its prediction
//! type says (H.262 7.6.5, Tables 7-13 and 7-14), then each coded block's samples added to it
//! (7.6.8), or put in its place in an intra macroblock.

use crate::bits::Bits;
use crate::block::{self, Block, Corrupt, Dc, Setup};
use crate::frame::{Out, Planes};
use crate::headers::{ChromaFormat, PictureType};
use crate::idct::idct;
use crate::macroblock::{Ctx, Mb, State};
use crate::motion::Motion;
use crate::predict::{Target, View, predict, predict_pair};
use crate::simd::{Dest, idct_add};
use crate::tables::{BACKWARD, FORWARD, INTRA, QUANTISER_SCALE, SCAN};

/// Forms the prediction of the macroblock at column `col` of row `row` into `out`.
pub(crate) fn prediction(
    ctx: &Ctx<'_>,
    mb: &Mb,
    col: usize,
    row: usize,
    out: &mut Out<'_>,
) -> Result<(), Corrupt> {
    let mut average = false;
    let frame = ctx.p.frame() && mb.motion == Motion::Frame;
    for (s, flag) in [(0, FORWARD), (1, BACKWARD)] {
        if mb.kind & flag == 0 {
            continue;
        }
        if frame {
            frame_motion(ctx, mb, s, (col, row), out, average)?;
        } else {
            for plane in 0..3 {
                one_plane(ctx, mb, s, plane, (col, row), out, average)?;
            }
        }
        average = true;
    }
    Ok(())
}

/// The prediction of direction `s` of a frame picture's macroblock with frame motion, the most
/// common kind, done as [`one_plane`] does it with less to work out: each plane from the
/// reference frame's at the macroblock's place, moved by the one vector scaled for the plane.
fn frame_motion(
    ctx: &Ctx<'_>,
    mb: &Mb,
    s: usize,
    (col, row): (usize, usize),
    out: &mut Out<'_>,
    average: bool,
) -> Result<(), Corrupt> {
    let frame = reference(ctx, s)?;
    let [first, ..] = mb.vectors.v;
    let vector = if s == 0 { first[0] } else { first[1] };
    let [y_data, cb_data, cr_data] = &mut out.planes;
    let [y_stride, c_stride, _] = out.stride;
    let mut t = Target {
        data: y_data,
        offset: col * 16,
        stride: y_stride,
        width: 16,
        height: 16,
    };
    let (x, y) = ((col * 16) as isize, (row * 16) as isize);
    predict(&frame.view(0), x, y, vector, &mut t, average);
    let h = ctx.p.chroma_lines();
    let target = |data| Target {
        data,
        offset: col * 8,
        stride: c_stride,
        width: 8,
        height: h,
    };
    let v = scaled(vector, 1, ctx.p.chroma);
    let (x, y) = ((col * 8) as isize, (row * h) as isize);
    let src = [&frame.view(1), &frame.view(2)];
    predict_pair(
        src,
        (x, y),
        v,
        [&mut target(cb_data), &mut target(cr_data)],
        average,
    );
    Ok(())
}

/// A macroblock's size in plane `plane`.
fn size(ctx: &Ctx<'_>, plane: usize) -> (usize, usize) {
    if plane == 0 {
        (16, 16)
    } else {
        (8, ctx.p.chroma_lines())
    }
}

/// A luma vector scaled for plane `plane` (7.6.3.7): halved, towards zero, across chroma.
fn scaled(v: [i32; 2], plane: usize, chroma: ChromaFormat) -> [i32; 2] {
    match (plane, chroma) {
        (0, _) => v,
        (_, ChromaFormat::Yuv420) => [v[0] / 2, v[1] / 2],
        (_, ChromaFormat::Yuv422) => [v[0] / 2, v[1]],
    }
}

/// The reference frame of direction `s`.
fn reference<'a>(ctx: &Ctx<'a>, s: usize) -> Result<&'a Planes, Corrupt> {
    let r = if s == 0 {
        ctx.refs.forward
    } else {
        ctx.refs.backward
    };
    r.ok_or(Corrupt)
}

/// In a field picture, reference field `parity` of direction `s`, plane `plane` (7.6.2.1): a
/// P-picture that is its frame's second field predicts from the frame's first field where it
/// names that field's parity.
fn field_ref<'a>(
    ctx: &Ctx<'a>,
    s: usize,
    parity: usize,
    plane: usize,
) -> Result<View<'a>, Corrupt> {
    let p = ctx.p;
    let own = s == 0
        && p.kind == PictureType::P
        && p.second_field
        && parity != p.coding.structure.parity();
    let frame = if own {
        ctx.refs.own.ok_or(Corrupt)?
    } else {
        reference(ctx, s)?
    };
    Ok(View::field(frame.view(plane), parity))
}

/// What one plane's prediction is formed from and into.
struct Plane<'a> {
    /// The macroblock's size in the plane.
    w: usize,
    h: usize,
    /// Its first sample's column.
    x: usize,
    data: &'a mut [u8],
    stride: usize,
    /// The vectors scaled for the plane, `vector[r][s]` for the direction being formed.
    v: [[i32; 2]; 4],
    /// `motion_vertical_field_select[r][s]` as parities.
    select: [usize; 2],
    average: bool,
}

/// Which of a row's lines a prediction fills: `height` lines from `first`, every `step`th.
#[derive(Debug, Clone, Copy)]
struct Lines {
    first: usize,
    step: usize,
    height: usize,
}

/// [`Lines`] from `first`, every `step`th, `height` of them.
const fn lines(first: usize, step: usize, height: usize) -> Lines {
    Lines {
        first,
        step,
        height,
    }
}

impl Plane<'_> {
    /// Predicts `lines`, the `height` lines from `first`, every `step`th of the row, from `src`
    /// at line `y` of it with vector `r`; averaged with what is there if `average`, or the
    /// plane's.
    fn put(&mut self, src: &View<'_>, y: usize, lines: Lines, r: usize, average: bool) {
        let Lines {
            first,
            step,
            height,
        } = lines;
        let mut t = Target {
            data: &mut *self.data,
            offset: first * self.stride + self.x,
            stride: self.stride * step,
            width: self.w,
            height,
        };
        let v = self.v.get(r).copied().unwrap_or_default();
        predict(
            src,
            self.x as isize,
            y as isize,
            v,
            &mut t,
            average || self.average,
        );
    }
}

/// The prediction of direction `s` for one plane.
fn one_plane(
    ctx: &Ctx<'_>,
    mb: &Mb,
    s: usize,
    plane: usize,
    (col, row): (usize, usize),
    out: &mut Out<'_>,
    average: bool,
) -> Result<(), Corrupt> {
    let (w, h) = size(ctx, plane);
    let chroma = ctx.p.chroma;
    let mut v = [[0; 2]; 4];
    for (v, r) in v.iter_mut().zip(&mb.vectors.v) {
        *v = scaled(r.get(s).copied().unwrap_or_default(), plane, chroma);
    }
    let select = mb
        .vectors
        .select
        .map(|r| usize::from(r.get(s).copied().unwrap_or(false)));
    let (Some(data), Some(&stride)) = (out.planes.get_mut(plane), out.stride.get(plane)) else {
        return Err(Corrupt);
    };
    let mut pl = Plane {
        w,
        h,
        x: col * w,
        data,
        stride,
        v,
        select,
        average,
    };
    if ctx.p.frame() {
        frame_picture(ctx, mb.motion, s, plane, row, &mut pl)
    } else {
        field_picture(ctx, mb.motion, s, plane, row, &mut pl)
    }
}

/// A frame picture's prediction for one plane (Table 7-14).
fn frame_picture(
    ctx: &Ctx<'_>,
    motion: Motion,
    s: usize,
    plane: usize,
    row: usize,
    pl: &mut Plane<'_>,
) -> Result<(), Corrupt> {
    let frame = reference(ctx, s)?.view(plane);
    let h = pl.h;
    match motion {
        Motion::Frame => pl.put(&frame, row * h, lines(0, 1, h), 0, false),
        Motion::Field => {
            for r in 0..2 {
                let src = View::field(frame, pl.select.get(r).copied().unwrap_or(0));
                pl.put(&src, row * h / 2, lines(r, 2, h / 2), r, false);
            }
        }
        Motion::Dual => {
            // Each field from the field of its own parity, averaged with the one from the
            // other parity through vector 2 (the top field) or 3 (the bottom).
            for r in 0..2 {
                pl.put(
                    &View::field(frame, r),
                    row * h / 2,
                    lines(r, 2, h / 2),
                    0,
                    false,
                );
                pl.put(
                    &View::field(frame, 1 - r),
                    row * h / 2,
                    lines(r, 2, h / 2),
                    2 + r,
                    true,
                );
            }
        }
        Motion::Half => return Err(Corrupt),
    }
    Ok(())
}

/// A field picture's prediction for one plane (Table 7-13).
fn field_picture(
    ctx: &Ctx<'_>,
    motion: Motion,
    s: usize,
    plane: usize,
    row: usize,
    pl: &mut Plane<'_>,
) -> Result<(), Corrupt> {
    let parity = ctx.p.coding.structure.parity();
    let h = pl.h;
    let sel = |r: usize| pl.select.get(r).copied().unwrap_or(0);
    match motion {
        Motion::Field | Motion::Frame => {
            let src = field_ref(ctx, s, sel(0), plane)?;
            pl.put(&src, row * h, lines(0, 1, h), 0, false);
        }
        Motion::Half => {
            let (top, bottom) = (sel(0), sel(1));
            pl.put(
                &field_ref(ctx, s, top, plane)?,
                row * h,
                lines(0, 1, h / 2),
                0,
                false,
            );
            pl.put(
                &field_ref(ctx, s, bottom, plane)?,
                row * h + h / 2,
                lines(h / 2, 1, h / 2),
                1,
                false,
            );
        }
        Motion::Dual => {
            pl.put(
                &field_ref(ctx, s, parity, plane)?,
                row * h,
                lines(0, 1, h),
                0,
                false,
            );
            pl.put(
                &field_ref(ctx, s, 1 - parity, plane)?,
                row * h,
                lines(0, 1, h),
                2,
                true,
            );
        }
    }
    Ok(())
}

/// Reads the macroblock's coded blocks and adds them to its prediction, or for an intra
/// macroblock puts them in place.
pub(crate) fn blocks(
    bits: &mut Bits<'_>,
    ctx: &Ctx<'_>,
    mb: &Mb,
    st: &mut State,
    col: usize,
    out: &mut Out<'_>,
) -> Result<(), Corrupt> {
    let p = ctx.p;
    let c = &p.coding;
    let intra = mb.kind & INTRA != 0;
    let scan = if c.alternate_scan { &SCAN[1] } else { &SCAN[0] };
    let scales = if c.q_scale_type {
        &QUANTISER_SCALE[1]
    } else {
        &QUANTISER_SCALE[0]
    };
    let scale = i32::from(scales.get(usize::from(st.scale_code)).copied().unwrap_or(0));
    let four22 = p.chroma == ChromaFormat::Yuv422;
    for b in 0..p.block_count() {
        if mb.coded & (1 << b) == 0 {
            continue;
        }
        let luma = b < 4;
        // Table 7-5: which weighting matrix.
        let w = usize::from(!intra) + if luma || !four22 { 0 } else { 2 };
        let Some(weights) = p.matrices.0.get(w) else {
            return Err(Corrupt);
        };
        let s = Setup {
            scan,
            weights,
            scale,
            mpeg1: p.mpeg1.is_some(),
        };
        st.block.clear();
        if intra {
            let cc = if luma { 0 } else { 1 + (b & 1) };
            let table = if c.intra_vlc_format {
                &ctx.t.dct[1]
            } else {
                &ctx.t.dct[0]
            };
            let dc_mult = 8 >> c.intra_dc_precision;
            let Some(predictor) = st.dc.get_mut(cc) else {
                return Err(Corrupt);
            };
            let dc = Dc {
                luma,
                predictor,
                mult: dc_mult,
            };
            block::intra(bits, ctx.t, &s, table, dc, &mut st.block)?;
        } else {
            block::non_intra(bits, &ctx.t.dct[0], &s, &mut st.block)?;
        }
        let (plane, offset, step) = place(p.chroma, b, mb.field_dct && p.frame(), col, &out.stride);
        let stride = out.stride.get(plane).copied().unwrap_or(0) * step;
        let Some(data) = out.planes.get_mut(plane) else {
            continue;
        };
        let mut dest = Dest {
            data,
            offset,
            stride,
            intra,
        };
        residual(&st.block, &mut st.samples, &mut dest);
    }
    Ok(())
}

/// Adds the inverse DCT of `block` to the prediction in `dest`, or for an intra block puts it
/// there (7.6.8): by [`idct_add`] where single precision settles every sample, else by the
/// transform with its exact rounding, `samples` holding its samples.
pub(crate) fn residual(block: &Block, samples: &mut [i32; 64], dest: &mut Dest<'_>) {
    if idct_add(block, dest) {
        return;
    }
    idct(&block.f, block.rows, block.cols, block.sum, samples);
    add(dest.data, dest.offset, dest.stride, samples, dest.intra);
}

/// Where block `b` of the macroblock at column `col` goes (Figures 6-10, 6-11, 6-13, 6-14):
/// its plane, its first sample, and how many of the row's lines apart its lines are.
fn place(
    chroma: ChromaFormat,
    b: usize,
    field_dct: bool,
    col: usize,
    stride: &[usize; 3],
) -> (usize, usize, usize) {
    let (plane, x, half) = if b < 4 {
        (0, col * 16 + (b & 1) * 8, b >> 1)
    } else if chroma == ChromaFormat::Yuv420 {
        // 4:2:0's chroma blocks are frame-organised whatever dct_type says (6.1.3).
        return (b - 3, col * 8, 1);
    } else {
        (1 + (b & 1), col * 8, (b - 4) >> 1)
    };
    let (line, step) = if field_dct { (half, 2) } else { (half * 8, 1) };
    (
        plane,
        line * stride.get(plane).copied().unwrap_or(0) + x,
        step,
    )
}

/// Adds `samples` to the prediction at `offset` (lines `stride` apart) and saturates (7.6.8),
/// or, for an intra block, puts them there saturated.
pub(crate) fn add(data: &mut [u8], offset: usize, stride: usize, samples: &[i32; 64], intra: bool) {
    for (j, f) in samples.as_chunks::<8>().0.iter().enumerate() {
        let at = offset + j * stride;
        let Some(line) = data.get_mut(at..at + 8) else {
            return;
        };
        for (d, &f) in line.iter_mut().zip(f) {
            let p = if intra { 0 } else { i32::from(*d) };
            *d = (p + f).clamp(0, 255) as u8;
        }
    }
}
