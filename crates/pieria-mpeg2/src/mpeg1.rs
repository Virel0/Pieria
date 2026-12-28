//! MPEG-1 video's slices (H.262, D.9.5). One starts anywhere in a row and may run on over the rows
//! after it, up to a whole picture, so a picture's slices decode one after another here, unless each
//! row has its own ([`apart`]), as encoders mostly write them; and codes that only stuff may come before a macroblock (D.9.2). The rest of what differs
//! from MPEG-2 is in the coefficients (`block.rs`), the vectors (`macroblock.rs`) and the headers.

use crate::bits::Bits;
use crate::block::Corrupt;
use crate::frame::{Params, Planes, RowInfo};
use crate::macroblock::{self, Ctx, State};
use crate::reconstruct::{blocks, prediction};
use crate::slice::{address_increment, header, mark};
use crate::tables::INTRA;

/// `macroblock_stuffing`, 11 bits.
const STUFFING: u32 = 0b000_0000_1111;

/// Passes over the stuffing before a macroblock.
pub(crate) fn stuffing(bits: &mut Bits<'_>) {
    while bits.peek(11) == STUFFING {
        bits.skip(11);
    }
}

/// Whether each row of a picture has one slice, from its first macroblock on, so that none has
/// to run on into another row and the rows decode apart, as MPEG-2's do.
pub(crate) fn apart(p: &Params, slices: &[(usize, usize, usize)], data: &[u8]) -> bool {
    let whole = |(row, &(at, start, end)): (usize, &(usize, usize, usize))| {
        let mut bits = Bits::new(data.get(start..end).unwrap_or_default());
        let begins = header(&mut bits, false).is_ok();
        stuffing(&mut bits);
        at == row && begins && address_increment(&mut bits, p.mb_width).is_ok_and(|n| n == 1)
    };
    slices.len() == p.mb_rows && slices.iter().enumerate().all(whole)
}

/// Decodes a picture's `slices`, each the row it starts in and where its bytes are in `data`, into
/// `planes`, noting in `rows` what each macroblock got.
pub(crate) fn rows(
    ctx: &Ctx<'_>,
    slices: &[(usize, usize, usize)],
    data: &[u8],
    planes: &mut Planes,
    rows: &mut [RowInfo],
) {
    for info in rows.iter_mut() {
        info.reset(ctx.p.mb_width);
    }
    for &(row, start, end) in slices {
        let data = data.get(start..end).unwrap_or_default();
        if slice(ctx, data, row, planes, rows).is_err()
            && let Some(info) = rows.get_mut(row)
        {
            info.errors += 1;
        }
    }
}

/// Decodes one slice that starts in row `row`.
fn slice(
    ctx: &Ctx<'_>,
    data: &[u8],
    row: usize,
    planes: &mut Planes,
    rows: &mut [RowInfo],
) -> Result<(), Corrupt> {
    let width = ctx.p.mb_width;
    let mut bits = Bits::new(data);
    let mut st = State::new(header(&mut bits, false)?.scale_code, ctx.p);
    // The place in the picture of the macroblock before the next, and whether that was decoded.
    let mut before = row * width;
    let mut first = true;
    loop {
        stuffing(&mut bits);
        let increment = address_increment(&mut bits, width * ctx.p.mb_rows)?;
        let address = before + increment - usize::from(first);
        if address >= width * ctx.p.mb_rows {
            return Err(Corrupt);
        }
        if !first {
            for skipped in before + 1..address {
                let mb = macroblock::skipped(ctx, &mut st)?;
                let (row, col) = (skipped / width, skipped % width);
                prediction(ctx, &mb, col, row, &mut ctx.p.row_out(planes, row))?;
                if let Some(info) = rows.get_mut(row) {
                    mark(info, col, None);
                }
            }
        }
        let (row, col) = (address / width, address % width);
        let mut out = ctx.p.row_out(planes, row);
        let mb = macroblock::header(&mut bits, ctx, &mut st)?;
        if mb.kind & INTRA == 0 {
            prediction(ctx, &mb, col, row, &mut out)?;
        }
        blocks(&mut bits, ctx, &mb, &mut st, col, &mut out)?;
        if bits.overrun() {
            return Err(Corrupt);
        }
        if let Some(info) = rows.get_mut(row) {
            mark(info, col, None);
        }
        (before, first) = (address, false);
        if bits.peek(23) == 0 {
            return Ok(());
        }
    }
}
