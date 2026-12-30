//! Reading a slice through without decoding it, for pictures handed on ([`crate::jobs`]): how far its
//! macroblocks can be read. It stops where [`crate::slice`] does, and at a macroblock predicted from
//! outside its reference picture, which H.262 doesn't allow (7.6.3.8), so a GPU's decoder is given
//! only macroblocks that follow the specification.

use crate::bits::Bits;
use crate::block::{Corrupt, pass};
use crate::headers::PictureType;
use crate::macroblock::{self, Ctx, Mb, State};
use crate::motion::Motion;
use crate::slice::{address_increment, header};
use crate::tables::{BACKWARD, FORWARD, INTRA};

/// What could be read of a slice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Through {
    /// The column after its last macroblock that could be; 0 where none could.
    pub(crate) until: usize,
    /// Where that macroblock ends, in bits.
    pub(crate) bits: usize,
    /// Whether the slice ends there, rather than going on with damage.
    pub(crate) whole: bool,
}

/// Reads the slice of macroblock row `row` whose bytes after its start code are `data`. `alone` says
/// that the picture is the second field of a frame with none before it, so that only the first field
/// can be referred to.
pub(crate) fn through(ctx: &Ctx<'_>, data: &[u8], row: usize, alone: bool) -> Through {
    let mut bits = Bits::new(data);
    let mut got = Through::default();
    let Ok(h) = header(&mut bits, ctx.p.extended_rows) else {
        return got;
    };
    let mut st = State::new(h.scale_code, ctx.p);
    let place = Place { row, alone };
    while let Ok(column) = place.next(&mut bits, ctx, &mut st, got.until) {
        got.until = column + 1;
        got.bits = bits.position();
        if bits.peek(23) == 0 {
            got.whole = true;
            break;
        }
    }
    got
}

/// Where a slice is, and what it can refer to.
struct Place {
    row: usize,
    alone: bool,
}

impl Place {
    /// Reads the next macroblock, those before it reaching up to column `until`, and gives its
    /// column.
    fn next(
        &self,
        bits: &mut Bits<'_>,
        ctx: &Ctx<'_>,
        st: &mut State,
        until: usize,
    ) -> Result<usize, Corrupt> {
        let p = ctx.p;
        let column = until + address_increment(bits, p.mb_width)? - 1;
        if column >= p.mb_width {
            return Err(Corrupt);
        }
        // The first macroblock's increment is its place: nothing is skipped there.
        let skipped = if until == 0 { column } else { until };
        for col in skipped..column {
            self.predicted(ctx, &macroblock::skipped(ctx, st)?, col)?;
        }
        let mb = macroblock::header(bits, ctx, st)?;
        self.predicted(ctx, &mb, column)?;
        let intra = mb.kind & INTRA != 0;
        let [first, second] = &ctx.t.dct;
        let table = if intra && p.coding.intra_vlc_format {
            second
        } else {
            first
        };
        for block in (0..p.block_count()).filter(|b| mb.coded & (1 << b) != 0) {
            pass(bits, ctx.t, table, intra.then_some(block < 4))?;
        }
        if bits.overrun() {
            return Err(Corrupt);
        }
        Ok(column)
    }

    /// Checks that every sample the macroblock at column `col` is predicted from is one of a
    /// reference picture's, there being one.
    fn predicted(&self, ctx: &Ctx<'_>, mb: &Mb, col: usize) -> Result<(), Corrupt> {
        if mb.kind & INTRA != 0 {
            return Ok(());
        }
        let (p, v) = (ctx.p, &mb.vectors);
        if self.alone && refers_to_its_own(mb, p.coding.structure.parity()) {
            return Err(Corrupt);
        }
        // The lines of the picture referred to, a frame or a field, and the block's place there.
        let lines = 16 * p.mb_rows as i32;
        let (y, frame) = (16 * self.row as i32, p.frame());
        let halves = [(0, y / 2, 8), (1, y / 2, 8)];
        let (blocks, lines): (&[_], _) = match (mb.motion, frame) {
            (Motion::Frame, _) | (Motion::Field, false) => (&[(0, y, 16)], lines),
            (Motion::Field, true) => (&halves, lines / 2),
            (Motion::Dual, true) => (&[(0, y / 2, 8), (2, y / 2, 8), (3, y / 2, 8)], lines / 2),
            (Motion::Dual, false) => (&[(0, y, 16), (2, y, 16)], lines),
            (Motion::Half, _) => (&[(0, y, 8), (1, y + 8, 8)], lines),
        };
        let (x, width) = (16 * col as i32, 16 * p.mb_width as i32);
        for (s, flag) in [(0, FORWARD), (1, BACKWARD)] {
            for &(r, y, height) in blocks.iter().filter(|_| mb.kind & flag != 0) {
                let of = v.v.get(r).and_then(|r| r.get(s)).ok_or(Corrupt)?;
                // Chroma's vector is luma's halved towards zero, so its block is inside too.
                if !(within(x, 16, of[0], width) && within(y, height, of[1], lines)) {
                    return Err(Corrupt);
                }
            }
        }
        Ok(())
    }
}

/// Whether `size` samples from `at`, moved by `by` half samples, are among the first `all`.
fn within(at: i32, size: i32, by: i32, all: i32) -> bool {
    let first = 2 * at + by;
    first >= 0 && first + 2 * size <= 2 * all
}

/// Whether a P-field's macroblock is predicted from a field of the picture's own `parity`, which for
/// a frame's second field is one of the frame before (7.6.2.1).
fn refers_to_its_own(mb: &Mb, parity: usize) -> bool {
    let [first, second] = mb.vectors.select.map(|r| usize::from(r[0]) == parity);
    match mb.motion {
        Motion::Dual => true,
        Motion::Half => first || second,
        Motion::Field | Motion::Frame => first,
    }
}

/// Whether a picture of `kind`, its frame's second field where `second`, has only that frame's first
/// field to refer to, no frame being held before it.
pub(crate) fn alone(kind: PictureType, second: bool, held: bool) -> bool {
    kind == PictureType::P && second && !held
}

#[cfg(test)]
mod tests;
