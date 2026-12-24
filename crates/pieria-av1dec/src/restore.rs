//! Loop restoration (7.17): each restoration unit's Wiener or self guided filter, applied a
//! 4x4 block at a time over stripes of 64 luma rows, reading the frame after CDEF inside a
//! stripe and the frame before it just outside.

use pieria_av1_tables::SGR_PARAMS;
use pieria_core::{Error, Limits};

use crate::frame::FrameCtx;
use crate::picture::Picture;
use crate::plane::{Grid, Plane};
use crate::tools::{Tool, Tools};
use crate::util::{at, clip1, round2};

/// Restoration types: `RESTORE_NONE`, `RESTORE_WIENER` and `RESTORE_SGRPROJ`; a frame's
/// plane may also have `RESTORE_SWITCHABLE`, 3, and its units then choose.
pub(crate) const NONE: u8 = 0;
pub(crate) const WIENER: u8 = 1;
pub(crate) const SGRPROJ: u8 = 2;

/// `SGRPROJ_RST_BITS` and the constants beside it.
const RST_BITS: u32 = 4;
const PRJ_BITS: u32 = 7;
const MTABLE_BITS: u32 = 20;
const RECIP_BITS: u32 = 12;
const SGR_BITS: u32 = 8;
/// `FILTER_BITS`, and `InterRound0` and `InterRound1` of a single prediction.
const FILTER_BITS: u32 = 7;
const ROUND0: u32 = 3;
const ROUND1: u32 = 11;

/// What a restoration unit read: `LrType`, `LrWiener`, `LrSgrSet` and `LrSgrXqd`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LrUnit {
    pub(crate) kind: u8,
    /// The three coded coefficients of the vertical filter, then of the horizontal one.
    pub(crate) wiener: [[i8; 3]; 2],
    pub(crate) sgr_set: u8,
    pub(crate) sgr_xqd: [i8; 2],
}

/// `count_units_in_frame( unitSize, frameSize )`.
pub(crate) fn count_units(unit_size: usize, frame_size: usize) -> usize {
    ((frame_size + (unit_size >> 1)) / unit_size.max(1)).max(1)
}

/// A frame's restoration units, for each plane.
#[derive(Debug, Default)]
pub(crate) struct LrUnits {
    pub(crate) planes: [Grid<LrUnit>; 3],
}

impl LrUnits {
    /// The units of the frame `f` describes; none for a plane that isn't restored.
    pub(crate) fn new(f: &FrameCtx<'_>, limits: &Limits) -> Result<Self, Error> {
        let mut units = Self::default();
        for (plane, grid) in units.planes.iter_mut().enumerate().take(f.num_planes) {
            if f.restoration_type(plane) != NONE {
                let [cols, rows] = f.restoration_units(plane);
                *grid = Grid::new(cols, rows, limits)?;
            }
        }
        Ok(units)
    }
}

impl FrameCtx<'_> {
    /// `FrameRestorationType[ plane ]`.
    pub(crate) fn restoration_type(&self, plane: usize) -> u8 {
        at(&self.hdr.loop_restoration.frame_restoration_type, plane)
    }

    /// `LoopRestorationSize[ plane ]`.
    pub(crate) fn restoration_size(&self, plane: usize) -> usize {
        usize::from(at(&self.hdr.loop_restoration.loop_restoration_size, plane)).max(1)
    }

    /// The size of plane `plane` once upscaled: `Round2( UpscaledWidth, subX )` and
    /// `Round2( FrameHeight, subY )`.
    pub(crate) fn upscaled_plane_size(&self, plane: usize) -> [usize; 2] {
        let (sub_x, sub_y) = self.sub(plane);
        let size = &self.hdr.size;
        [
            (size.upscaled_width as usize + sub_x) >> sub_x,
            (size.frame_height as usize + sub_y) >> sub_y,
        ]
    }

    /// `unitCols` and `unitRows` of a plane.
    pub(crate) fn restoration_units(&self, plane: usize) -> [usize; 2] {
        let unit = self.restoration_size(plane);
        self.upscaled_plane_size(plane)
            .map(|size| count_units(unit, size))
    }
}

/// What a block is restored from: the plane after CDEF and the plane before it, the plane's
/// last sample each way, and the stripe the block lies in.
struct Source<'a> {
    cdef: &'a Plane,
    deblocked: &'a Plane,
    end_x: i32,
    end_y: i32,
    stripe_start: i32,
    stripe_end: i32,
}

impl Source<'_> {
    /// The get source sample process (7.17.6).
    fn get(&self, x: i32, y: i32) -> i32 {
        let x = x.clamp(0, self.end_x) as usize;
        let y = y.clamp(0, self.end_y);
        let sample = if y < self.stripe_start {
            self.deblocked
                .get(x, y.max(self.stripe_start - 2).max(0) as usize)
        } else if y > self.stripe_end {
            self.deblocked.get(x, y.min(self.stripe_end + 2) as usize)
        } else {
            self.cdef.get(x, y as usize)
        };
        i32::from(sample)
    }
}

/// A block to restore: where it lies in its plane, and its size. Every sample of it lies
/// in one restoration unit and one stripe, and it starts on an even row.
#[derive(Debug, Clone, Copy)]
struct Area {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

/// What the filters work in, kept from block to block.
#[derive(Debug, Default)]
struct Work {
    /// The Wiener filter's rows after its horizontal pass.
    rows: Vec<i32>,
    /// `A` and `B` of the box filter, with one more sample all round the block.
    a: Vec<i32>,
    b: Vec<i32>,
    /// `flt0` and `flt1`.
    flt: [Vec<i32>; 2],
}

/// The Wiener filter process (7.17.4) with the Wiener coefficient process (7.17.5).
fn wiener(
    src: &Source<'_>,
    unit: &LrUnit,
    area: Area,
    depth: u32,
    out: &mut Plane,
    work: &mut Work,
) {
    let full = |coded: [i8; 3]| {
        let c = coded.map(i32::from);
        [
            c[0],
            c[1],
            c[2],
            128 - 2 * (c[0] + c[1] + c[2]),
            c[2],
            c[1],
            c[0],
        ]
    };
    let (vfilter, hfilter) = (full(unit.wiener[0]), full(unit.wiener[1]));
    let offset = 1 << (depth + FILTER_BITS - ROUND0 - 1);
    let limit = (1 << (depth + 1 + FILTER_BITS - ROUND0)) - 1;
    let (x, y) = (area.x as i32, area.y as i32);
    work.rows.clear();
    for r in 0..area.h + 6 {
        for c in 0..area.w {
            let s: i32 = hfilter
                .iter()
                .enumerate()
                .map(|(t, &tap)| tap * src.get(x + c as i32 + t as i32 - 3, y + r as i32 - 3))
                .sum();
            work.rows
                .push(round2(s, ROUND0).clamp(-offset, limit - offset));
        }
    }
    for r in 0..area.h {
        for c in 0..area.w {
            let s: i32 = vfilter
                .iter()
                .enumerate()
                .map(|(t, &tap)| tap * at(&work.rows, (r + t) * area.w + c))
                .sum();
            out.set(area.x + c, area.y + r, clip1(round2(s, ROUND1), depth));
        }
    }
}

/// `Round2( x, n )` for the box filter's wider sums.
fn round2_wide(x: i64, n: u32) -> i64 {
    if n == 0 { x } else { (x + (1 << (n - 1))) >> n }
}

/// The box filter process (7.17.3) for one pass, into `work.flt[pass]`, a row of the block
/// after another. Gives whether the pass runs: its radius isn't 0.
fn box_filter(
    src: &Source<'_>,
    set: usize,
    pass: usize,
    area: Area,
    depth: u32,
    work: &mut Work,
) -> bool {
    let r = i32::from(at(&SGR_PARAMS, set * 4 + pass * 2));
    if r == 0 {
        return false;
    }
    let eps = i64::from(at(&SGR_PARAMS, set * 4 + pass * 2 + 1));
    let n = i64::from((2 * r + 1) * (2 * r + 1));
    let n2e = n * n * eps;
    let s = ((1i64 << MTABLE_BITS) + n2e / 2) / n2e;
    let one_over_n = ((1i64 << RECIP_BITS) + n / 2) / n;
    let stride = area.w + 2;
    work.a.clear();
    work.b.clear();
    for i in 0..area.h + 2 {
        for j in 0..stride {
            let (mut a, mut b) = (0i64, 0i64);
            for dy in -r..=r {
                for dx in -r..=r {
                    let x = area.x as i32 + j as i32 - 1 + dx;
                    let c = i64::from(src.get(x, area.y as i32 + i as i32 - 1 + dy));
                    a += c * c;
                    b += c;
                }
            }
            let a = round2_wide(a, 2 * (depth - 8));
            let d = round2_wide(b, depth - 8);
            let p = (a * n - d * d).max(0);
            let z = round2_wide(p * s, MTABLE_BITS);
            let a2 = if z >= 255 {
                256
            } else if z == 0 {
                1
            } else {
                ((z << SGR_BITS) + z / 2) / (z + 1)
            };
            let b2 = ((1 << SGR_BITS) - a2) * b * one_over_n;
            work.a.push(a2 as i32);
            work.b.push(round2_wide(b2, RECIP_BITS) as i32);
        }
    }
    let Some(out) = work.flt.get_mut(pass) else {
        return false;
    };
    out.clear();
    for i in 0..area.h {
        let shift = if pass == 0 && i & 1 == 1 { 4 } else { 5 };
        for j in 0..area.w {
            let (mut a, mut b) = (0i64, 0i64);
            for dy in 0..3usize {
                for dx in 0..3usize {
                    // The first pass reads the rows above and below every other row only.
                    let weight = match (pass, (i + dy) & 1, dx == 1 || (pass == 1 && dy == 1)) {
                        (0, 1, _) => 0,
                        (0, _, true) => 6,
                        (0, _, false) => 5,
                        (_, _, true) => 4,
                        (_, _, false) => 3,
                    };
                    let place = (i + dy) * stride + j + dx;
                    a += weight * i64::from(at(&work.a, place));
                    b += weight * i64::from(at(&work.b, place));
                }
            }
            let v = a * i64::from(src.cdef.get(area.x + j, area.y + i)) + b;
            out.push(round2_wide(v, SGR_BITS + shift - RST_BITS) as i32);
        }
    }
    true
}

/// The self guided filter process (7.17.2).
fn self_guided(
    src: &Source<'_>,
    unit: &LrUnit,
    area: Area,
    depth: u32,
    out: &mut Plane,
    work: &mut Work,
) {
    let set = usize::from(unit.sgr_set);
    let ran = [
        box_filter(src, set, 0, area, depth, work),
        box_filter(src, set, 1, area, depth, work),
    ];
    let (w0, w1) = (i32::from(unit.sgr_xqd[0]), i32::from(unit.sgr_xqd[1]));
    let w2 = (1 << PRJ_BITS) - w0 - w1;
    let [flt0, flt1] = &work.flt;
    for i in 0..area.h {
        for j in 0..area.w {
            let u = i32::from(src.cdef.get(area.x + j, area.y + i)) << RST_BITS;
            let place = i * area.w + j;
            let mut v = w1 * u;
            v += w0 * if ran[0] { at(flt0, place) } else { u };
            v += w2 * if ran[1] { at(flt1, place) } else { u };
            out.set(
                area.x + j,
                area.y + i,
                clip1(round2(v, RST_BITS + PRJ_BITS), depth),
            );
        }
    }
}

/// Restores one plane: the loop restore block process (7.17.1) for each of its blocks. The
/// process takes blocks of 4x4 luma samples; larger ones give the same where each lies in
/// one stripe and one restoration unit, and a plane is cut into those here.
fn restore_plane(
    f: &FrameCtx<'_>,
    units: &Grid<LrUnit>,
    frames: [&Plane; 2],
    out: &mut Plane,
    plane: usize,
    tools: &mut Tools,
) {
    let (_, sub_y) = f.sub(plane);
    let unit_size = f.restoration_size(plane);
    let [unit_cols, unit_rows] = f.restoration_units(plane);
    let [plane_w, plane_h] = f.upscaled_plane_size(plane);
    let [cdef, deblocked] = frames;
    let mut work = Work::default();
    // Stripes are 64 luma rows high and start 8 rows above a multiple of 64.
    let stripe_h = 64 >> sub_y;
    let first = 8 >> sub_y;
    let mut y = 0;
    while y < plane_h {
        let stripe = (y + first) / stripe_h;
        let stripe_start = (stripe * stripe_h) as i32 - first as i32;
        let end = ((stripe + 1) * stripe_h - first).min(plane_h);
        let unit_row = (unit_rows - 1).min((y + first) / unit_size);
        let src = Source {
            cdef,
            deblocked,
            end_x: plane_w as i32 - 1,
            end_y: plane_h as i32 - 1,
            stripe_start,
            stripe_end: stripe_start + stripe_h as i32 - 1,
        };
        let mut x = 0;
        while x < plane_w {
            let unit_col = (unit_cols - 1).min(x / unit_size);
            // The last unit of a row takes what is left of it.
            let next = if unit_col + 1 == unit_cols {
                plane_w
            } else {
                (unit_col + 1) * unit_size
            };
            let area = Area {
                x,
                y,
                w: next.min(plane_w) - x,
                h: end - y,
            };
            let unit = units.get(unit_col, unit_row);
            match unit.kind {
                WIENER => {
                    tools.hit(Tool::Wiener);
                    wiener(&src, &unit, area, f.bit_depth, out, &mut work);
                }
                SGRPROJ => {
                    tools.hit(Tool::SelfGuided);
                    self_guided(&src, &unit, area, f.bit_depth, out, &mut work);
                }
                _ => {}
            }
            x += area.w.max(1);
        }
        y = end.max(y + 1);
    }
}

/// The loop restoration process: `out`, a copy of the upscaled frame after CDEF (`frames[0]`),
/// takes the restored samples; `frames[1]` is the upscaled frame before CDEF.
pub(crate) fn loop_restoration(
    f: &FrameCtx<'_>,
    units: &LrUnits,
    frames: [&Picture; 2],
    out: &mut Picture,
    tools: &mut Tools,
) {
    let [cdef, deblocked] = frames;
    for plane in 0..f.num_planes {
        if f.restoration_type(plane) == NONE {
            continue;
        }
        let (Some(units), Some(cdef), Some(deblocked), Some(out)) = (
            units.planes.get(plane),
            cdef.planes.get(plane),
            deblocked.planes.get(plane),
            out.planes.get_mut(plane),
        ) else {
            continue;
        };
        restore_plane(f, units, [cdef, deblocked], out, plane, tools);
    }
}

#[cfg(test)]
mod tests;
