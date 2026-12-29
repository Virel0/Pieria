//! The slice data of an MBAFF frame (ITU-T H.264, 7.3.4 with `MbaffFrameFlag` 1): macroblocks
//! in pairs, each pair's `mb_field_decoding_flag` read with its first macroblock not skipped,
//! or inferred from the pairs left of it and above it (7.4.4). A skipped top macroblock is
//! decoded only once its pair's flag is known, as the note to 7.4.4 asks.

use super::{Batch, Slice, SliceKind, forget, skipped};
use crate::bits::Bits;
use crate::cabac::Cabac;
use crate::cavlc::mb::Cavlc;
use crate::error::Corrupt;
use crate::layer::macroblock;
use crate::picture::{Current, Kind, Pairs};
use crate::rows::Rows;
use crate::sample::Kept;

/// `mb_field_decoding_flag` inferred for the pair whose top macroblock is `g` (7.4.4): the
/// left pair's in the slice, else the one above's, else frame.
fn inferred(pic: &Current, g: usize, slice: u32) -> bool {
    let w = pic.mbs_x;
    let decoded = |t: usize| pic.mbs.get(t).is_some_and(|m| m.slice == slice);
    let left = (!g.is_multiple_of(w))
        .then(|| g - 1)
        .filter(|&t| decoded(t));
    let above = g.checked_sub(2 * w).filter(|&t| decoded(t));
    left.or(above).is_some_and(|t| pic.mb(t).field)
}

/// Gives the pair whose top macroblock is `g` the flag `field`, so its neighbours are found as
/// its kind says before its macroblocks are decoded, none of them kept from before. A pair an
/// earlier slice decoded is left as it is: the slice breaks off there.
fn set_field(pic: &mut Current, g: usize, field: bool, rows: &Rows<'_>) -> Result<(), Corrupt> {
    if rows.taken(g) || rows.taken(g + pic.mbs_x) {
        return Err(Corrupt);
    }
    let w = pic.mbs_x;
    for t in [g, g + w] {
        if let Some(m) = pic.mbs.get_mut(t) {
            m.field = field;
        }
    }
    pic.seen.forget();
    Ok(())
}

/// `mb_field_decoding_flag` with CABAC (9.3.3.1.1.2): its context counts the pairs left and
/// above that are field pairs.
fn field_flag<S: Kept>(e: &mut Cabac<'_, Pairs<S>>, pic: &Current, g: usize, slice: u32) -> bool {
    let w = pic.mbs_x;
    let field = |t: Option<usize>| {
        t.and_then(|t| pic.mbs.get(t))
            .is_some_and(|m| m.slice == slice && m.field)
    };
    let left = (!g.is_multiple_of(w)).then(|| g - 1);
    let inc = usize::from(field(left)) + usize::from(field(g.checked_sub(2 * w)));
    e.decision(70 + inc) == 1
}

/// Decodes a pair's macroblock at address `addr` (grid index `g`) as `field` says: skipped, or
/// read with `read`. Takes it back to be concealed if its syntax broke off.
fn one<S: Kept>(
    s: &mut Slice<'_>,
    pic: &mut Current,
    (addr, g, field, skip): (usize, usize, bool, bool),
    rows: &mut Rows<'_>,
    read: impl FnOnce(&mut Slice<'_>, &mut Current) -> Result<(), Corrupt>,
) -> Result<(), Corrupt> {
    if rows.taken(g) {
        return Err(Corrupt);
    }
    s.mb_parity = field.then_some(addr % 2 == 1);
    if skip {
        skipped::<Pairs<S>>(s, pic, g);
    } else if let Err(c) = read(s, pic) {
        forget(pic, g);
        return Err(c);
    }
    Ok(())
}

/// Decodes the slice data of a CABAC slice of an MBAFF frame from `bits`, starting at the pair
/// `first` (`first_mb_in_slice`). Gives how many macroblocks it decoded before it ended or
/// broke off.
pub(crate) fn cabac<S: Kept>(
    s: &mut Slice<'_>,
    pic: &mut Current,
    batch: &mut Batch,
    mut bits: Bits<'_>,
    (first, rows): (usize, &mut Rows<'_>),
) -> (usize, Result<(), Corrupt>) {
    let total = pic.mbs.len();
    bits.align();
    let Ok(mut e) = Cabac::<Pairs<S>>::new(bits, s) else {
        return (0, Err(Corrupt));
    };
    // A pair's macroblocks are reconstructed as they are read: none waits.
    let Some(coeffs) = batch.coeffs() else {
        return (0, Err(Corrupt));
    };
    let mut addr = 2 * first;
    let result = (|| {
        loop {
            if addr + 1 >= total {
                return Err(Corrupt);
            }
            let (g, w) = (pic.grid(addr), pic.mbs_x);
            let guess = inferred(pic, g, s.num);
            set_field(pic, g, guess, rows)?;
            let p = s.kind != SliceKind::I;
            let top_skip = p && e.skip_flag(s, pic, g)?;
            let (field, bottom_skip) = if top_skip {
                // The bottom macroblock's skip flag comes first, its contexts found with the
                // flag inferred; then the pair's flag, if the bottom one isn't skipped.
                if let Some(m) = pic.mbs.get_mut(g) {
                    *m = s.info(if s.kind == SliceKind::B {
                        Kind::BSkip
                    } else {
                        Kind::PSkip
                    });
                    m.field = guess;
                }
                let bottom_skip = e.skip_flag(s, pic, g + w)?;
                let field = if bottom_skip {
                    guess
                } else {
                    field_flag(&mut e, pic, g, s.num)
                };
                (field, Some(bottom_skip))
            } else {
                (field_flag(&mut e, pic, g, s.num), None)
            };
            set_field(pic, g, field, rows)?;
            one::<S>(s, pic, (addr, g, field, top_skip), rows, |s, pic| {
                macroblock(&mut e, s, pic, coeffs, g)
            })?;
            if top_skip {
                e.no_qp_delta_skip();
            }
            if e.overrun() {
                // The macroblock read past the slice's data: what it read there isn't its own.
                forget(pic, g);
                return Err(Corrupt);
            }
            rows.decoded(pic, g);
            addr += 1;
            let bottom_skip = match bottom_skip {
                Some(skip) => skip,
                None => p && e.skip_flag(s, pic, g + w)?,
            };
            one::<S>(s, pic, (addr, g + w, field, bottom_skip), rows, |s, pic| {
                macroblock(&mut e, s, pic, coeffs, g + w)
            })?;
            if bottom_skip {
                e.no_qp_delta_skip();
            }
            addr += 1;
            if e.overrun() {
                forget(pic, g + w);
                return Err(Corrupt);
            }
            rows.decoded(pic, g + w);
            if e.end_of_slice()? {
                return Ok(());
            }
            if e.overrun() {
                return Err(Corrupt);
            }
        }
    })();
    (addr - 2 * first, result)
}

/// Decodes the slice data of a CAVLC slice of an MBAFF frame, as [`cabac`] does.
pub(crate) fn cavlc<S: Kept>(
    s: &mut Slice<'_>,
    pic: &mut Current,
    batch: &mut Batch,
    bits: Bits<'_>,
    (first, rows): (usize, &mut Rows<'_>),
) -> (usize, Result<(), Corrupt>) {
    let total = pic.mbs.len();
    let mut e = Cavlc::<Pairs<S>>::new(bits, s.kind);
    let Some(coeffs) = batch.coeffs() else {
        return (0, Err(Corrupt));
    };
    let mut addr = 2 * first;
    // The flag of the pair being decoded, once known.
    let mut pair: Option<bool> = None;
    let result = (|| {
        loop {
            let mut run = 0;
            if s.kind != SliceKind::I {
                run = e.bits.ue() as usize;
                if run > total.saturating_sub(addr) {
                    return Err(Corrupt);
                }
            }
            for k in 0..run {
                let g = pic.grid(addr);
                if addr % 2 == 0 {
                    // A pair whose bottom macroblock is coded reads its flag first.
                    let both = k + 1 < run;
                    let field = if both || !e.bits.more_data() {
                        inferred(pic, g, s.num)
                    } else {
                        e.bits.bit()
                    };
                    set_field(pic, g, field, rows)?;
                    pair = Some(field);
                }
                let field = pair.unwrap_or(false);
                one::<S>(s, pic, (addr, g, field, true), rows, |_, _| Ok(()))?;
                rows.decoded(pic, g);
                addr += 1;
            }
            if run > 0 && !e.bits.more_data() {
                return Ok(());
            }
            if addr >= total {
                return Err(Corrupt);
            }
            let g = pic.grid(addr);
            if addr % 2 == 0 {
                let field = e.bits.bit();
                set_field(pic, g, field, rows)?;
                pair = Some(field);
            }
            let field = pair.unwrap_or(false);
            one::<S>(s, pic, (addr, g, field, false), rows, |s, pic| {
                macroblock(&mut e, s, pic, coeffs, g)
            })?;
            addr += 1;
            if e.bits.overrun() {
                forget(pic, g);
                return Err(Corrupt);
            }
            rows.decoded(pic, g);
            if !e.bits.more_data() {
                return Ok(());
            }
        }
    })();
    (addr - 2 * first, result)
}

#[cfg(test)]
mod tests;
