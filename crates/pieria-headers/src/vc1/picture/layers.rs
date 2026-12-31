//! The picture layer's fields in the order tables 16 to 24 and 82 to 84 give them.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::{Coding, FrameCoding, MvMode, PictureHeader, PictureType, plane};
use crate::invalid;

pub(super) mod fields;

/// Table 36's `PQUANT` for each `PQINDEX` where the quantizer is implicit; index 0 is reserved.
const IMPLICIT_PQUANT: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
    24, 25, 27, 29, 31,
];

/// Table 46 (P, `PQUANT` above 12) and table 47 (12 or below) by the code's place: 1b, 01b,
/// 001b, 0000b, 0001b. Tables 49 and 50 (`MVMODE2`) are their first four rows.
const P_LOW_RATE: [MvMode; 5] = [
    MvMode::HalfPelBilinear,
    MvMode::OneMv,
    MvMode::HalfPel,
    MvMode::Mixed,
    MvMode::IntensityCompensation,
];
const P_HIGH_RATE: [MvMode; 5] = [
    MvMode::OneMv,
    MvMode::Mixed,
    MvMode::HalfPel,
    MvMode::HalfPelBilinear,
    MvMode::IntensityCompensation,
];

/// The next `n` bits (at most 8) as a byte.
fn bits(r: &mut BitReader<'_>, n: u32) -> Result<u8, Error> {
    u8::try_from(r.read_bits(n)?).map_err(|_| invalid("a field wider than a byte"))
}

/// A code of up to `most` 1 bits ended by a 0 (or by reaching `most`): how many 1s.
pub(super) fn ones(r: &mut BitReader<'_>, most: u8) -> Result<u8, Error> {
    let mut n = 0;
    while n < most && r.read_bit()? {
        n += 1;
    }
    Ok(n)
}

/// A code of up to `most` 0 bits ended by a 1 (or by reaching `most`): how many 0s.
fn zeros(r: &mut BitReader<'_>, most: u8) -> Result<u8, Error> {
    let mut n = 0;
    while n < most && !r.read_bit()? {
        n += 1;
    }
    Ok(n)
}

/// A Simple or Main profile picture's fields up to its type, a BI picture's still B.
pub(super) fn simple_main_type(
    r: &mut BitReader<'_>,
    c: &Coding,
    h: &mut PictureHeader,
) -> Result<(), Error> {
    if c.frame_interpolation {
        r.skip_bits(1)?; // INTERPFRM
    }
    r.skip_bits(2)?; // FRMCNT
    if c.range_reduction {
        h.range_reduced = r.read_bit()?;
    }
    h.kind = if c.max_b_frames == 0 {
        if r.read_bit()? {
            PictureType::P
        } else {
            PictureType::I
        }
    } else {
        // Table 34: 1b P, 01b I, 00b B or BI.
        match zeros(r, 2)? {
            0 => PictureType::P,
            1 => PictureType::I,
            _ => PictureType::B,
        }
    };
    Ok(())
}

/// A Simple or Main profile picture (tables 16, 17, 19 and 21).
pub(super) fn simple_main(
    r: &mut BitReader<'_>,
    c: &Coding,
    h: &mut PictureHeader,
) -> Result<(), Error> {
    simple_main_type(r, c, h)?;
    if h.kind == PictureType::B {
        h.bfraction = bfraction(r, c)?;
        if h.bfraction == 22 {
            h.kind = PictureType::Bi;
        }
    }
    if matches!(h.kind, PictureType::I | PictureType::Bi) {
        r.skip_bits(7)?; // BF
    }
    quantizer(r, c, h)?;
    if c.extended_mv {
        h.mvrange = ones(r, 3)?;
    }
    if c.multires && matches!(h.kind, PictureType::I | PictureType::P) {
        h.respic = bits(r, 2)?;
    }
    match h.kind {
        PictureType::I | PictureType::Bi | PictureType::Skipped => intra(r, c, h),
        PictureType::P => progressive_p(r, c, h),
        PictureType::B => progressive_b(r, c, h),
    }
}

/// An Advanced profile frame picture's type (table 33).
pub(super) fn frame_type(r: &mut BitReader<'_>) -> Result<PictureType, Error> {
    Ok(match ones(r, 4)? {
        0 => PictureType::P,
        1 => PictureType::B,
        2 => PictureType::I,
        3 => PictureType::Bi,
        _ => PictureType::Skipped,
    })
}

/// An Advanced profile frame (tables 18, 20, 22, 23 and 82 to 84).
pub(super) fn advanced(
    r: &mut BitReader<'_>,
    c: &Coding,
    h: &mut PictureHeader,
) -> Result<(), Error> {
    if c.interlace {
        h.fcm = match ones(r, 2)? {
            0 => FrameCoding::Progressive,
            1 => FrameCoding::FrameInterlace,
            _ => {
                return Err(Error::Unsupported {
                    at: 0,
                    what: "VC-1 interlaced field pictures",
                });
            }
        };
    }
    h.kind = frame_type(r)?;
    if c.frame_counter && h.kind != PictureType::Skipped {
        r.skip_bits(8)?; // TFCNTR
    }
    display(r, c, h)?;
    if h.kind == PictureType::Skipped {
        return Ok(());
    }
    h.rounding = r.read_bit()?;
    let progressive = h.fcm == FrameCoding::Progressive;
    if c.interlace {
        r.skip_bits(1)?; // UVSAMP
    }
    if c.frame_interpolation && progressive {
        r.skip_bits(1)?; // INTERPFRM
    }
    if h.kind == PictureType::B && progressive {
        h.bfraction = bfraction(r, c)?;
    }
    quantizer(r, c, h)?;
    if c.postproc_flag {
        h.postproc = bits(r, 2)?;
    }
    if h.kind == PictureType::B && !progressive {
        h.bfraction = bfraction(r, c)?;
    }
    match (h.kind, progressive) {
        (PictureType::I | PictureType::Bi | PictureType::Skipped, _) => intra(r, c, h),
        (PictureType::P, true) => progressive_p(r, c, h),
        (PictureType::B, true) => progressive_b(r, c, h),
        (PictureType::P | PictureType::B, false) => interlaced_inter(r, c, h),
    }
}

/// The pull-down and pan-scan fields (7.1.1.17 to 7.1.1.24), the windows counted by figure 93.
fn display(r: &mut BitReader<'_>, c: &Coding, h: &mut PictureHeader) -> Result<(), Error> {
    let fields = c.interlace && !c.psf;
    let mut repeats = 0;
    if c.pulldown {
        if fields {
            h.tff = r.read_bit()?;
            repeats = u64::from(r.read_bit()?); // RFF
        } else {
            repeats = r.read_bits(2)?; // RPTFRM
        }
    }
    if c.panscan && r.read_bit()? {
        let windows = if fields { 2 } else { 1 } + repeats;
        r.skip_bits(windows * (18 + 18 + 14 + 14))?;
    }
    Ok(())
}

/// `PQINDEX`, `HALFQP` and `PQUANTIZER`, with `PQUANT` and the quantizer they give
/// (7.1.1.6 to 7.1.1.8, table 259).
fn quantizer(r: &mut BitReader<'_>, c: &Coding, h: &mut PictureHeader) -> Result<(), Error> {
    h.pqindex = bits(r, 5)?;
    if h.pqindex == 0 {
        return Err(invalid("a VC-1 PQINDEX of 0, which is reserved"));
    }
    if h.pqindex <= 8 {
        h.halfqp = r.read_bit()?;
    }
    h.pquant = if c.quantizer == 0 {
        IMPLICIT_PQUANT
            .get(usize::from(h.pqindex))
            .copied()
            .unwrap_or(0)
    } else {
        h.pqindex
    };
    h.uniform = match c.quantizer {
        0 => h.pqindex <= 8,
        1 => r.read_bit()?,
        2 => false,
        _ => true,
    };
    Ok(())
}

/// `BFRACTION` (table 40) as its row: the three-bit codes 0 to 6, then the seven-bit codes
/// 1110000b to 1111111b as 7 to 22. Refused: 1111110b, which is reserved, and in the Advanced
/// profile 1111111b, which is reserved there and marks a BI picture in the others (7.1.1.14).
fn bfraction(r: &mut BitReader<'_>, c: &Coding) -> Result<u8, Error> {
    let short = bits(r, 3)?;
    if short < 7 {
        return Ok(short);
    }
    match 7 + bits(r, 4)? {
        21 => Err(invalid("a VC-1 BFRACTION of 1111110b, which is reserved")),
        22 if c.profile == super::Profile::Advanced => Err(invalid(
            "a VC-1 BFRACTION of 1111111b, which the Advanced profile reserves",
        )),
        code => Ok(code),
    }
}

/// The rest of an I or BI picture: `FIELDTX`, `ACPRED`, `CONDOVER` and `OVERFLAGS` where the
/// Advanced profile has them, the transform tables, and `VOPDQUANT` (Advanced only).
fn intra(r: &mut BitReader<'_>, c: &Coding, h: &mut PictureHeader) -> Result<(), Error> {
    let advanced = c.profile == super::Profile::Advanced;
    if advanced {
        if h.fcm == FrameCoding::FrameInterlace {
            h.planes.fieldtx = Some(plane(r, c)?);
        }
        h.planes.acpred = Some(plane(r, c)?);
        if c.overlap && h.pquant <= 8 {
            h.condover = match ones(r, 2)? {
                0 => 0,
                1 => 2,
                _ => 3,
            };
            if h.condover == 3 {
                h.planes.overflags = Some(plane(r, c)?);
            }
        }
    }
    h.transacfrm = ones(r, 2)?;
    h.transacfrm2 = ones(r, 2)?;
    h.transdctab = r.read_bit()?;
    if advanced && c.dquant != 0 {
        vopdquant(r, c, h)?;
    }
    Ok(())
}

/// The rest of a progressive P picture (tables 19 and 20).
fn progressive_p(r: &mut BitReader<'_>, c: &Coding, h: &mut PictureHeader) -> Result<(), Error> {
    if c.profile == super::Profile::Advanced && c.extended_mv {
        h.mvrange = ones(r, 3)?;
    }
    let table = if h.pquant > 12 {
        &P_LOW_RATE
    } else {
        &P_HIGH_RATE
    };
    let mode = |n: u8| table.get(usize::from(n)).copied().unwrap_or_default();
    // 1b, 01b, 001b, then 0000b and 0001b.
    let place = match zeros(r, 3)? {
        3 => 3 + u8::from(r.read_bit()?),
        n => n,
    };
    h.mv_mode = mode(place);
    let mut effective = h.mv_mode;
    if h.mv_mode == MvMode::IntensityCompensation {
        h.mv_mode2 = mode(zeros(r, 3)?);
        effective = h.mv_mode2;
        h.intensity = Some((bits(r, 6)?, bits(r, 6)?));
    }
    if effective == MvMode::Mixed {
        h.planes.mvtypemb = Some(plane(r, c)?);
    }
    h.planes.skipmb = Some(plane(r, c)?);
    h.mvtab = bits(r, 2)?;
    h.cbptab = bits(r, 2)?;
    transform(r, c, h)
}

/// The rest of a progressive B picture (tables 21 and 22).
fn progressive_b(r: &mut BitReader<'_>, c: &Coding, h: &mut PictureHeader) -> Result<(), Error> {
    if c.profile == super::Profile::Advanced && c.extended_mv {
        h.mvrange = ones(r, 3)?;
    }
    // Table 48: 1b 1-MV, 0b 1-MV half-pel bilinear.
    h.mv_mode = if r.read_bit()? {
        MvMode::OneMv
    } else {
        MvMode::HalfPelBilinear
    };
    h.planes.directmb = Some(plane(r, c)?);
    h.planes.skipmb = Some(plane(r, c)?);
    h.mvtab = bits(r, 2)?;
    h.cbptab = bits(r, 2)?;
    transform(r, c, h)
}

/// The rest of an interlaced frame P or B picture (tables 83 and 84).
fn interlaced_inter(r: &mut BitReader<'_>, c: &Coding, h: &mut PictureHeader) -> Result<(), Error> {
    if c.extended_mv {
        h.mvrange = ones(r, 3)?;
    }
    if c.extended_dmv {
        h.dmvrange = ones(r, 3)?;
    }
    let p = h.kind == PictureType::P;
    if p {
        h.four_mv_switch = r.read_bit()?;
    }
    if r.read_bit()? {
        // INTCOMP, always 0 in B pictures (9.1.1.29).
        h.intensity = Some((bits(r, 6)?, bits(r, 6)?));
    }
    if !p {
        h.planes.directmb = Some(plane(r, c)?);
    }
    h.planes.skipmb = Some(plane(r, c)?);
    h.mbmodetab = bits(r, 2)?;
    h.mvtab = bits(r, 2)?;
    h.cbptab = bits(r, 3)?;
    h.two_mv_bp_tab = bits(r, 2)?;
    if !p || h.four_mv_switch {
        h.four_mv_bp_tab = bits(r, 2)?;
    }
    transform(r, c, h)
}

/// `VOPDQUANT`, `TTMBF`, `TTFRM`, `TRANSACFRM` and `TRANSDCTAB`, which end every P and B
/// picture.
fn transform(r: &mut BitReader<'_>, c: &Coding, h: &mut PictureHeader) -> Result<(), Error> {
    if c.dquant != 0 {
        vopdquant(r, c, h)?;
    }
    if c.vstransform {
        h.ttmbf = r.read_bit()?;
        if h.ttmbf {
            h.ttfrm = bits(r, 2)?;
        }
    }
    h.transacfrm = ones(r, 2)?;
    h.transdctab = r.read_bit()?;
    Ok(())
}

/// `VOPDQUANT` (table 24).
fn vopdquant(r: &mut BitReader<'_>, c: &Coding, h: &mut PictureHeader) -> Result<(), Error> {
    let d = &mut h.dquant;
    let alt = match c.dquant {
        2 => {
            d.in_frame = true;
            true
        }
        1 => {
            d.in_frame = r.read_bit()?;
            if d.in_frame {
                d.profile = bits(r, 2)?;
                match d.profile {
                    1 => d.double_edge = bits(r, 2)?,
                    2 => d.single_edge = bits(r, 2)?,
                    3 => d.bilevel = r.read_bit()?,
                    _ => {}
                }
            }
            d.in_frame && !(d.profile == 3 && !d.bilevel)
        }
        _ => return Err(invalid("a VC-1 DQUANT of 3, which is reserved")),
    };
    if alt {
        let pqdiff = bits(r, 3)?;
        d.alt_pquant = if pqdiff == 7 {
            bits(r, 5)?
        } else {
            h.pquant.saturating_add(pqdiff + 1)
        };
    }
    Ok(())
}
