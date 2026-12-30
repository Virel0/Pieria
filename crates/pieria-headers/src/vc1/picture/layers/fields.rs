//! The picture layer of interlaced field pictures (clause 9.1.1, tables 85 to 89): what the
//! frame's two fields share, then each field's own header.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::super::{Coding, FieldFrame, FieldHeader, FrameCoding, MvMode, PictureHeader, plane};
use super::{P_HIGH_RATE, P_LOW_RATE, bfraction, bits, display, intra, ones, quantizer, transform};
use super::{PictureType, zeros};
use crate::invalid;

/// Table 105: the first and second field's types by `FPTYPE`.
const FIELD_TYPES: [[PictureType; 2]; 8] = [
    [PictureType::I, PictureType::I],
    [PictureType::I, PictureType::P],
    [PictureType::P, PictureType::I],
    [PictureType::P, PictureType::P],
    [PictureType::B, PictureType::B],
    [PictureType::B, PictureType::Bi],
    [PictureType::Bi, PictureType::B],
    [PictureType::Bi, PictureType::Bi],
];

/// The fields before the first field's own header (table 85).
pub(in super::super) fn frame(r: &mut BitReader<'_>, c: &Coding) -> Result<FieldFrame, Error> {
    if !c.interlace || ones(r, 2)? != 2 {
        return Err(invalid("a VC-1 picture that isn't a pair of fields"));
    }
    let fptype = usize::from(bits(r, 3)?);
    let kinds = FIELD_TYPES.get(fptype).copied().unwrap_or_default();
    if c.frame_counter {
        r.skip_bits(8)?; // TFCNTR
    }
    let mut h = PictureHeader {
        tff: true,
        ..PictureHeader::default()
    };
    display(r, c, &mut h)?;
    let rounding = r.read_bit()?;
    r.skip_bits(1)?; // UVSAMP
    let mut f = FieldFrame {
        kinds,
        tff: h.tff,
        rounding,
        ..FieldFrame::default()
    };
    if fptype < 4 {
        if c.refdist {
            // Table 106: 0 to 2 in two bits, then 3 and up as that many more 1s and a 0.
            f.refdist = match bits(r, 2)? {
                3 => 3 + ones(r, 14)?,
                n => n,
            };
            if f.refdist > 16 {
                return Err(invalid("a VC-1 REFDIST above 16"));
            }
        }
    } else {
        f.bfraction = bfraction(r, c)?;
    }
    f.header_bits = r.position();
    Ok(f)
}

/// One field's own header (tables 87 to 89), `c` being the coding with a field's height.
pub(in super::super) fn field(
    r: &mut BitReader<'_>,
    c: &Coding,
    frame: &FieldFrame,
    second: bool,
) -> Result<PictureHeader, Error> {
    let [first_kind, second_kind] = frame.kinds;
    let mut h = PictureHeader {
        fcm: FrameCoding::FieldInterlace,
        kind: if second { second_kind } else { first_kind },
        tff: frame.tff,
        rounding: frame.rounding,
        bfraction: frame.bfraction,
        ..PictureHeader::default()
    };
    let mut f = FieldHeader {
        second,
        bottom: frame.tff == second,
        refdist: frame.refdist,
        ..FieldHeader::default()
    };
    quantizer(r, c, &mut h)?;
    if c.postproc_flag {
        h.postproc = bits(r, 2)?;
    }
    if !matches!(h.kind, PictureType::P | PictureType::B) {
        h.field = Some(f);
        intra(r, c, &mut h)?;
        return Ok(h);
    }
    let p = h.kind == PictureType::P;
    // A B field refers to two fields each way.
    f.two_references = !p || r.read_bit()?;
    if !f.two_references {
        f.second_reference = r.read_bit()?;
    }
    if c.extended_mv {
        h.mvrange = ones(r, 3)?;
    }
    if c.extended_dmv {
        h.dmvrange = ones(r, 3)?;
    }
    let table = if h.pquant > 12 {
        &P_LOW_RATE
    } else {
        &P_HIGH_RATE
    };
    let mode = |n: u8| table.get(usize::from(n)).copied().unwrap_or_default();
    if p {
        let place = match zeros(r, 3)? {
            3 => 3 + u8::from(r.read_bit()?),
            n => n,
        };
        h.mv_mode = mode(place);
        if h.mv_mode == MvMode::IntensityCompensation {
            h.mv_mode2 = mode(zeros(r, 3)?);
            // Table 109: 1b both fields, 00b the top one, 01b the bottom one.
            let which = if r.read_bit()? {
                0
            } else {
                1 + u8::from(r.read_bit()?)
            };
            let one = (bits(r, 6)?, bits(r, 6)?);
            f.intensity = match which {
                0 => [Some(one), Some((bits(r, 6)?, bits(r, 6)?))],
                1 => [Some(one), None],
                _ => [None, Some(one)],
            };
        }
    } else {
        // Tables 107 and 108 are the P tables' first four rows.
        h.mv_mode = mode(zeros(r, 3)?);
        h.planes.forwardmb = Some(plane(r, c)?);
    }
    let mixed = h.mv_mode == MvMode::Mixed
        || (h.mv_mode == MvMode::IntensityCompensation && h.mv_mode2 == MvMode::Mixed);
    h.mbmodetab = bits(r, 3)?;
    h.mvtab = bits(r, if f.two_references { 3 } else { 2 })?;
    h.cbptab = bits(r, 3)?;
    if mixed {
        h.four_mv_bp_tab = bits(r, 2)?;
    }
    h.field = Some(f);
    transform(r, c, &mut h)?;
    Ok(h)
}
