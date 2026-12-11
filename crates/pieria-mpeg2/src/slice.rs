//! A macroblock row's slices (H.262 6.2.4): each slice's header, then its macroblocks, with the
//! skipped ones between them (7.6.6). Slices are independent of each other, and a slice stays
//! within its row (6.1.2), so each row can be decoded apart from the others.

use crate::bits::Bits;
use crate::block::Corrupt;
use crate::frame::{Out, RowInfo};
use crate::macroblock::{self, Ctx, State};
use crate::reconstruct::{blocks, prediction};
use crate::tables::{INTRA, MB_ESCAPE};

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

/// Decodes one slice.
fn slice(
    ctx: &Ctx<'_>,
    data: &[u8],
    row: usize,
    out: &mut Out<'_>,
    info: &mut RowInfo,
) -> Result<(), Corrupt> {
    let mut bits = Bits::new(data);
    if ctx.p.extended_rows {
        bits.skip(3); // slice_vertical_position_extension, read when the slices were found
    }
    let scale_code = bits.read(5) as u8;
    if scale_code == 0 {
        return Err(Corrupt);
    }
    if bits.peek(1) == 1 {
        // slice_extension_flag, intra_slice, slice_picture_id_enable, slice_picture_id, then
        // any extra_information_slice bytes, each after a set bit.
        bits.skip(9);
        while bits.bit() {
            bits.skip(8);
        }
    } else {
        bits.skip(1);
    }
    let mut st = State::new(scale_code, ctx.p);
    let mut previous: Option<usize> = None;
    loop {
        let increment = address_increment(&mut bits, ctx)?;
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
fn address_increment(bits: &mut Bits<'_>, ctx: &Ctx<'_>) -> Result<usize, Corrupt> {
    let mut escapes = 0usize;
    loop {
        match ctx.t.address.read(bits).ok_or(Corrupt)? {
            MB_ESCAPE => {
                escapes += 33;
                if escapes > ctx.p.mb_width {
                    return Err(Corrupt);
                }
            }
            v => return Ok(escapes + usize::from(v)),
        }
    }
}

/// Notes macroblock `col` as decoded, with its concealment vector if it has one.
fn mark(info: &mut RowInfo, col: usize, conceal: Option<[i32; 3]>) {
    if let Some(d) = info.decoded.get_mut(col) {
        *d = true;
    }
    if let Some(c) = info.conceal.get_mut(col) {
        *c = conceal;
    }
}
