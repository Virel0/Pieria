//! Loop restoration (7.17): the decoder's Wiener and self guided filters, chosen for each
//! restoration unit of each plane, which the encoder runs on its reconstruction after CDEF so
//! that later frames predict from what a decoder holds; and the choice of each unit's filter.
//!
//! The frame is filtered in stripes 64 luma rows high, offset 8 rows up; inside a stripe the
//! filters read the CDEF output, and up to 2 rows above and below it the deblocked frame
//! (7.17.6). Units are squares of `LoopRestorationSize` samples counted from the top left, their
//! rows offset up like the stripes, the last row and column of units taking what is left. The
//! frames here have no superres, so the upscaled frames are the frames themselves.

mod choose;
pub(crate) mod code;
mod sgr;
mod wiener;

#[cfg(test)]
pub(crate) use choose::choose;
pub(crate) use choose::choose_on;

use crate::deblock::Area;
use crate::plane::Plane;

/// `FrameRestorationType` and `LrType` values (6.10.15).
pub(crate) mod kind {
    /// `RESTORE_NONE`.
    pub(crate) const NONE: u8 = 0;
    /// `RESTORE_WIENER`.
    pub(crate) const WIENER: u8 = 1;
    /// `RESTORE_SGRPROJ`.
    pub(crate) const SGRPROJ: u8 = 2;
    /// `RESTORE_SWITCHABLE`, of a frame only.
    pub(crate) const SWITCHABLE: u8 = 3;
}

/// How one restoration unit is filtered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Unit {
    /// `RESTORE_NONE`: left as CDEF made it.
    #[default]
    None,
    /// `RESTORE_WIENER`, with `LrWiener[ pass ][ 0..3 ]`: the vertical filter's coefficients,
    /// then the horizontal one's.
    Wiener([[i32; 3]; 2]),
    /// `RESTORE_SGRPROJ`, with `LrSgrSet` and `LrSgrXqd`.
    Sgr {
        /// `LrSgrSet`, 0 to 15.
        set: usize,
        /// `LrSgrXqd[ 0..2 ]`.
        xqd: [i32; 2],
    },
}

/// `lr_params( )` and every unit's filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Restoration {
    /// `FrameRestorationType` of each plane, one of [`kind`].
    pub(crate) kind: [u8; 3],
    /// `lr_unit_shift`: luma units are `64 << unit_shift` samples square.
    pub(crate) unit_shift: u8,
    /// `lr_uv_shift`: chroma units are half luma's if 1.
    pub(crate) uv_shift: u8,
    /// Each plane's units, by rows.
    pub(crate) units: [Vec<Unit>; 3],
}

impl Restoration {
    /// A frame without loop restoration.
    pub(crate) fn none() -> Self {
        Self {
            kind: [kind::NONE; 3],
            unit_shift: 0,
            uv_shift: 0,
            units: Default::default(),
        }
    }

    /// `UsesLr`.
    pub(crate) fn uses_lr(&self) -> bool {
        self.kind.iter().any(|&k| k != kind::NONE)
    }

    /// `LoopRestorationSize[ plane ]`.
    pub(crate) fn unit_size(&self, plane: usize) -> usize {
        let luma = 64usize << self.unit_shift;
        if plane == 0 {
            luma
        } else {
            luma >> self.uv_shift
        }
    }

    /// The unit at `row`, `col` of `plane`.
    pub(crate) fn unit(&self, plane: usize, area: Area, row: usize, col: usize) -> Unit {
        let (cols, _) = units_across(self.unit_size(plane), area, plane);
        self.units
            .get(plane)
            .and_then(|u| u.get(row * cols + col))
            .copied()
            .unwrap_or_default()
    }
}

/// The visible size of `plane`: `Round2( FrameWidth, subX )` by `Round2( FrameHeight, subY )`.
pub(crate) fn plane_size(area: Area, plane: usize) -> (usize, usize) {
    let sub = usize::from(plane > 0);
    ((area.width + sub) >> sub, (area.height + sub) >> sub)
}

/// `count_units_in_frame( unitSize, frameSize )`.
fn count_units(unit_size: usize, frame_size: usize) -> usize {
    ((frame_size + (unit_size >> 1)) / unit_size).max(1)
}

/// The units across and down `plane` (`unitCols`, `unitRows`).
pub(crate) fn units_across(unit_size: usize, area: Area, plane: usize) -> (usize, usize) {
    let (w, h) = plane_size(area, plane);
    (count_units(unit_size, w), count_units(unit_size, h))
}

/// The units of `plane` whose filters the superblock at 4 × 4 block `r`, `c` codes, as
/// `read_lr( r, c, BLOCK_64X64 )` lists them, in order.
pub(crate) fn units_of_superblock(
    unit_size: usize,
    area: Area,
    plane: usize,
    r: usize,
    c: usize,
) -> Vec<(usize, usize)> {
    let sub = usize::from(plane > 0);
    let (cols, rows) = units_across(unit_size, area, plane);
    let step = 4 >> sub;
    let row_start = (r * step).div_ceil(unit_size);
    let row_end = rows.min(((r + 16) * step).div_ceil(unit_size));
    let col_start = (c * step).div_ceil(unit_size);
    let col_end = cols.min(((c + 16) * step).div_ceil(unit_size));
    let mut out = Vec::new();
    for row in row_start..row_end {
        for col in col_start..col_end {
            out.push((row, col));
        }
    }
    out
}

/// A part of a unit inside one stripe: the rectangle of samples `x0..x1` by `y0..y1` of the
/// plane, with the samples the filters may read around it.
pub(crate) struct Piece {
    /// The first column.
    pub(crate) x0: usize,
    /// One past the last column.
    pub(crate) x1: usize,
    /// The first row.
    pub(crate) y0: usize,
    /// One past the last row.
    pub(crate) y1: usize,
    /// `get_source_sample` at every column from `x0 - 4` to `x1 + 4` and row from `y0 - 4` to
    /// `y1 + 4`, by rows.
    source: Vec<i32>,
}

/// How far around a piece its source samples reach.
const BORDER: usize = 4;

impl Piece {
    /// The piece of `plane` from `x0` to `x1` and `y0` to `y1`, inside the stripe from
    /// `stripe_start` (`StripeStartY`, which may be negative) to `stripe_end`, of the
    /// deblocked frame `deblocked` and CDEF's output `cdef`.
    fn new(
        planes: (&Plane, &Plane),
        size: (usize, usize),
        stripe: (isize, isize),
        (x0, x1): (usize, usize),
        (y0, y1): (usize, usize),
    ) -> Self {
        let (deblocked, cdef) = planes;
        let (end_x, end_y) = (size.0 as isize - 1, size.1 as isize - 1);
        let width = x1 - x0 + 2 * BORDER;
        let height = y1 - y0 + 2 * BORDER;
        let mut source = Vec::with_capacity(width * height);
        for i in 0..height {
            // get_source_sample( ) (7.17.6) for row y0 + i - BORDER.
            let y = (y0 as isize + i as isize - BORDER as isize).clamp(0, end_y);
            let (frame, y) = if y < stripe.0 {
                (deblocked, y.max(stripe.0 - 2))
            } else if y > stripe.1 {
                (deblocked, y.min(stripe.1 + 2))
            } else {
                (cdef, y)
            };
            for j in 0..width {
                let x = (x0 as isize + j as isize - BORDER as isize).clamp(0, end_x);
                source.push(frame.at(x as usize, y as usize));
            }
        }
        Self {
            x0,
            x1,
            y0,
            y1,
            source,
        }
    }

    /// `get_source_sample` at `dx`, `dy` from the piece's top left, each from `-4` on.
    pub(crate) fn at(&self, dx: isize, dy: isize) -> i32 {
        let width = self.x1 - self.x0 + 2 * BORDER;
        let (x, y) = (dx + BORDER as isize, dy + BORDER as isize);
        if x < 0 || y < 0 {
            return 0;
        }
        self.source
            .get(y as usize * width + x as usize)
            .copied()
            .unwrap_or(0)
    }

    /// The piece's width and height.
    pub(crate) fn size(&self) -> (usize, usize) {
        (self.x1 - self.x0, self.y1 - self.y0)
    }
}

/// The pieces of every unit of `plane`, by unit (rows of units, then columns): each unit
/// split at the stripes it crosses.
pub(crate) fn pieces(
    deblocked: &Plane,
    cdef: &Plane,
    area: Area,
    plane: usize,
    unit_size: usize,
) -> Vec<Vec<Piece>> {
    let sub = usize::from(plane > 0);
    let size = plane_size(area, plane);
    let (cols, rows) = units_across(unit_size, area, plane);
    let mut out: Vec<Vec<Piece>> = (0..cols * rows).map(|_| Vec::new()).collect();
    let (stripe_h, offset) = (64 >> sub, 8 >> sub);
    let mut stripe = 0;
    loop {
        let start = (64 * stripe as isize - 8) >> sub;
        let end = start + stripe_h as isize - 1;
        let y0 = start.max(0) as usize;
        if y0 >= size.1 {
            break;
        }
        let y1 = ((end + 1) as usize).min(size.1);
        let row = ((y0 + offset) / unit_size).min(rows - 1);
        for col in 0..cols {
            let x0 = col * unit_size;
            let x1 = if col + 1 == cols {
                size.0
            } else {
                x0 + unit_size
            };
            let piece = Piece::new((deblocked, cdef), size, (start, end), (x0, x1), (y0, y1));
            if let Some(unit) = out.get_mut(row * cols + col) {
                unit.push(piece);
            }
        }
        stripe += 1;
    }
    out
}

/// The loop restoration process (7.17): `LrFrame` from the deblocked frame and CDEF's output.
pub(crate) fn apply(
    deblocked: &[Plane; 3],
    cdef: &[Plane; 3],
    area: Area,
    lr: &Restoration,
) -> [Plane; 3] {
    let mut out = cdef.clone();
    for (plane, out) in out.iter_mut().enumerate() {
        if lr.kind.get(plane).is_none_or(|&k| k == kind::NONE) {
            continue;
        }
        let (Some(d), Some(c)) = (deblocked.get(plane), cdef.get(plane)) else {
            continue;
        };
        let size = lr.unit_size(plane);
        let (cols, _) = units_across(size, area, plane);
        for (i, unit) in pieces(d, c, area, plane, size).iter().enumerate() {
            let filter = lr.unit(plane, area, i / cols, i % cols);
            for piece in unit {
                let filtered = filter_piece(piece, filter, area.bit_depth);
                write(out, piece, &filtered);
            }
        }
    }
    out
}

/// `piece` filtered with `unit`'s filter, by rows; its CDEF samples for [`Unit::None`].
pub(crate) fn filter_piece(piece: &Piece, unit: Unit, bit_depth: u8) -> Vec<i32> {
    match unit {
        Unit::None => {
            let (w, h) = piece.size();
            (0..h)
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .map(|(x, y)| piece.at(x as isize, y as isize))
                .collect()
        }
        Unit::Wiener(coeffs) => wiener::filter(piece, coeffs, bit_depth),
        Unit::Sgr { set, xqd } => sgr::filter(piece, set, xqd, bit_depth),
    }
}

/// Writes `samples`, `piece`'s filtered samples by rows, into `out`.
fn write(out: &mut Plane, piece: &Piece, samples: &[i32]) {
    let (w, _) = piece.size();
    for (i, line) in samples.chunks(w.max(1)).enumerate() {
        for (j, &v) in line.iter().enumerate() {
            out.set(piece.x0 + j, piece.y0 + i, v as u16);
        }
    }
}

/// `Round2( x, n )` of a signed `x`, `n` at least 1.
fn round2(x: i64, n: u32) -> i64 {
    (x + (1 << (n - 1))) >> n
}

#[cfg(test)]
mod tests;
