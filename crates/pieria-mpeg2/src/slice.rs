//! A macroblock row's slices (H.262 6.2.4): each slice's header, then its macroblocks, with the
//! skipped ones between them (7.6.6). Slices are independent of each other, and a slice stays
//! within its row (6.1.2), so each row can be decoded apart from the others. So can MPEG-1's where
//! each row has its own ([`mpeg1::apart`]).

use crate::bits::Bits;
use crate::block::Corrupt;
use crate::frame::{Out, RowInfo};
use crate::macroblock::{self, Ctx, State};
use crate::mpeg1;
use crate::reconstruct::{blocks, prediction};
use crate::tables::{INTRA, MB_ESCAPE, TABLES};

/// Decodes the slices of macroblock row `row`, `slices` being each one's bytes after its start
/// code, into `out`, noting in `info` what each macroblock got.
pub(crate) fn row<'s>(
    ctx: &Ctx<'_>,
    slices: impl Iterator<Item = &'s [u8]>,
    row: usize,
    out: &mut Out<'_>,
    info: &mut RowInfo,
) {
    info.reset(ctx.p.mb_width);
    for data in slices {
        if slice(ctx, data, row, out, info).is_err() {
            info.errors += 1;
        }
    }
}

/// A slice's header (6.2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    /// `quantiser_scale_code`, 1 to 31.
    pub(crate) scale_code: u8,
    /// `intra_slice`.
    pub(crate) intra: bool,
}

/// Reads a slice's header, leaving `bits` at its first macroblock; `extended_rows` where it
/// carries `slice_vertical_position_extension`, read when the slices were found.
pub(crate) fn header(bits: &mut Bits<'_>, extended_rows: bool) -> Result<Header, Corrupt> {
    if extended_rows {
        bits.skip(3);
    }
    let scale_code = bits.read(5) as u8;
    if scale_code == 0 {
        return Err(Corrupt);
    }
    let mut intra = false;
    if bits.bit() {
        // slice_extension_flag, then intra_slice, slice_picture_id_enable, slice_picture_id, and
        // any extra_information_slice bytes, each after a set bit.
        intra = bits.bit();
        bits.skip(7);
        while bits.bit() {
            bits.skip(8);
        }
    }
    Ok(Header { scale_code, intra })
}

/// Decodes one slice.
fn slice(
    ctx: &Ctx<'_>,
    data: &[u8],
    row: usize,
    out: &mut Out<'_>,
    info: &mut RowInfo,
) -> Result<(), Corrupt> {
    let mut bits = Bits::new(data);
    let Header { scale_code, .. } = header(&mut bits, ctx.p.extended_rows)?;
    let mut st = State::new(scale_code, ctx.p);
    let mut previous: Option<usize> = None;
    loop {
        if ctx.p.mpeg1.is_some() {
            mpeg1::stuffing(&mut bits);
        }
        let increment = address_increment(&mut bits, ctx.p.mb_width)?;
        let address = match previous {
            None => increment - 1,
            Some(p) => p + increment,
        };
        if address >= ctx.p.mb_width {
            return Err(Corrupt);
        }
        if let Some(p) = previous {
            for col in p + 1..address {
                let mb = macroblock::skipped(ctx, &mut st)?;
                prediction(ctx, &mb, col, row, out)?;
                mark(info, col, None);
            }
        }
        let mb = macroblock::header(&mut bits, ctx, &mut st)?;
        if mb.kind & INTRA == 0 {
            prediction(ctx, &mb, address, row, out)?;
        }
        blocks(&mut bits, ctx, &mb, &mut st, address, out)?;
        if bits.overrun() {
            return Err(Corrupt);
        }
        let conceal =
            (mb.kind & INTRA != 0 && ctx.p.coding.concealment_motion_vectors).then(|| {
                let v = mb.vectors.v[0][0];
                [v[0], v[1], i32::from(mb.vectors.select[0][0])]
            });
        mark(info, address, conceal);
        previous = Some(address);
        if bits.peek(23) == 0 {
            return Ok(());
        }
    }
}

/// Reads `macroblock_address_increment` with any `macroblock_escape`s before it (6.3.17).
pub(crate) fn address_increment(bits: &mut Bits<'_>, mb_width: usize) -> Result<usize, Corrupt> {
    let mut escapes = 0usize;
    loop {
        match TABLES.address.read(bits).ok_or(Corrupt)? {
            MB_ESCAPE => {
                escapes += 33;
                if escapes > mb_width {
                    return Err(Corrupt);
                }
            }
            v => return Ok(escapes + usize::from(v)),
        }
    }
}

/// Notes macroblock `col` as decoded, with its concealment vector if it has one.
pub(crate) fn mark(info: &mut RowInfo, col: usize, conceal: Option<[i32; 3]>) {
    if let Some(d) = info.decoded.get_mut(col) {
        *d = true;
    }
    if let Some(c) = info.conceal.get_mut(col) {
        *c = conceal;
    }
}
