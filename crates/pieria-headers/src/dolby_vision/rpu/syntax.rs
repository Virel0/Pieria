//! The RPU's header and prediction payload, field by field as US 10,701,399 B2 gives them in
//! tables A-1-2 to A-1-8, read and written.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::bits::BitWriter;
use super::{
    Coef, Frame, Nlq, NlqHeader, Piece, Prediction, Rpu, Sequence, dm, invalid, unsupported,
};

/// The most pivots a component's mapping may have: `num_pivots_minus2` is at most 15
/// (ETSI GS CCM 001, 5.3.2).
const MAX_PIVOTS_MINUS2: u64 = 15;
/// The largest `vdr_rpu_id` and `prev_vdr_rpu_id` (table A-2-3's semantics).
const MAX_RPU_ID: u64 = 15;

/// Reads `rpu_data()` up to its CRC: the header, the prediction, the display management data,
/// and the bits after it.
pub(super) fn read(r: &mut BitReader<'_>, earlier: Option<&Sequence>) -> Result<Rpu, Error> {
    if r.read_bits(6)? != 2 {
        return Err(unsupported("an RPU type other than 2"));
    }
    let rpu_format = u16::try_from(r.read_bits(11)?).unwrap_or(u16::MAX);
    if rpu_format & 0x700 != 0 {
        return Err(unsupported("an RPU format of a later major version"));
    }
    let vdr_rpu_profile = small(r.read_bits(4)?);
    let vdr_rpu_level = small(r.read_bits(4)?);
    let sequence = if r.read_bit()? {
        Some(read_sequence(r)?)
    } else {
        None
    };
    let seq = sequence
        .as_ref()
        .or(earlier)
        .ok_or(invalid("an RPU without sequence information before it"))?;
    let dm_present = r.read_bit()?;
    let prediction = if r.read_bit()? {
        Prediction::Previous(rpu_id(r.read_ue()?)?)
    } else {
        Prediction::Sent(Box::new(read_frame(r, seq)?))
    };
    let dm = if dm_present { Some(dm::read(r)?) } else { None };
    let tail = dm::read_tail(r)?;
    Ok(Rpu {
        rpu_format,
        vdr_rpu_profile,
        vdr_rpu_level,
        sequence,
        prediction,
        dm,
        tail,
    })
}

/// Writes `rpu_data()` up to its CRC, byte-aligned.
pub(super) fn write(rpu: &Rpu, earlier: Option<&Sequence>) -> Result<Vec<u8>, Error> {
    let seq = rpu
        .sequence
        .as_ref()
        .or(earlier)
        .ok_or(invalid("an RPU without sequence information before it"))?;
    if rpu.rpu_format & 0x700 != 0 {
        return Err(unsupported("an RPU format of a later major version"));
    }
    let mut w = BitWriter::default();
    w.put(2, 6);
    w.put(u64::from(rpu.rpu_format), 11);
    w.put(u64::from(rpu.vdr_rpu_profile), 4);
    w.put(u64::from(rpu.vdr_rpu_level), 4);
    w.flag(rpu.sequence.is_some());
    if let Some(s) = &rpu.sequence {
        write_sequence(&mut w, s);
    }
    w.flag(rpu.dm.is_some());
    match &rpu.prediction {
        Prediction::Previous(id) => {
            w.flag(true);
            w.ue(*id);
        }
        Prediction::Sent(frame) => {
            w.flag(false);
            write_frame(&mut w, frame, seq)?;
        }
    }
    if let Some(dm) = &rpu.dm {
        dm::write(&mut w, dm);
    }
    dm::write_tail(&mut w, &rpu.tail)?;
    Ok(w.into_bytes())
}

fn read_sequence(r: &mut BitReader<'_>) -> Result<Sequence, Error> {
    let chroma_resampling_explicit_filter = r.read_bit()?;
    let coefficient_data_type = small(r.read_bits(2)?);
    let coefficient_log2_denom = match coefficient_data_type {
        0 => bounded(r.read_ue()?, 32, "a coefficient_log2_denom over 32")?,
        1 => 0,
        _ => return Err(unsupported("a reserved coefficient data type")),
    };
    let vdr_rpu_normalized_idc = small(r.read_bits(2)?);
    let bl_video_full_range = r.read_bit()?;
    let depth = |r: &mut BitReader<'_>| bounded(r.read_ue()?, 8, "a bit depth over 16 bits");
    let bl_bit_depth_minus8 = depth(r)?;
    let el_bit_depth_minus8 = depth(r)?;
    let vdr_bit_depth_minus8 = depth(r)?;
    let spatial_resampling_filter = r.read_bit()?;
    let reserved_zero_3bits = small(r.read_bits(3)?);
    if reserved_zero_3bits != 0 {
        return Err(unsupported("an RPU with its reserved header bits set"));
    }
    Ok(Sequence {
        chroma_resampling_explicit_filter,
        coefficient_data_type,
        coefficient_log2_denom,
        vdr_rpu_normalized_idc,
        bl_video_full_range,
        bl_bit_depth_minus8,
        el_bit_depth_minus8,
        vdr_bit_depth_minus8,
        spatial_resampling_filter,
        reserved_zero_3bits,
        el_spatial_resampling_filter: r.read_bit()?,
        disable_residual: r.read_bit()?,
    })
}

fn write_sequence(w: &mut BitWriter, s: &Sequence) {
    w.flag(s.chroma_resampling_explicit_filter);
    w.put(u64::from(s.coefficient_data_type), 2);
    if s.coefficient_data_type == 0 {
        w.ue(u64::from(s.coefficient_log2_denom));
    }
    w.put(u64::from(s.vdr_rpu_normalized_idc), 2);
    w.flag(s.bl_video_full_range);
    w.ue(u64::from(s.bl_bit_depth_minus8));
    w.ue(u64::from(s.el_bit_depth_minus8));
    w.ue(u64::from(s.vdr_bit_depth_minus8));
    w.flag(s.spatial_resampling_filter);
    w.put(u64::from(s.reserved_zero_3bits), 3);
    w.flag(s.el_spatial_resampling_filter);
    w.flag(s.disable_residual);
}

fn read_frame(r: &mut BitReader<'_>, seq: &Sequence) -> Result<Frame, Error> {
    let vdr_rpu_id = rpu_id(r.read_ue()?)?;
    let mapping_color_space = r.read_ue()?;
    let mapping_chroma_format_idc = r.read_ue()?;
    let mut pivots: [Vec<u16>; 3] = Default::default();
    for list in &mut pivots {
        let count = bounded(r.read_ue()?, MAX_PIVOTS_MINUS2, "more than 17 pivots")? + 2;
        for _ in 0..count {
            list.push(u16::try_from(r.read_bits(seq.bl_bit_depth())?).unwrap_or(0));
        }
    }
    let nlq_header = if seq.disable_residual {
        None
    } else {
        let method = small(r.read_bits(3)?);
        let pivots = read_nlq_pivots(r, seq)?;
        Some(NlqHeader { method, pivots })
    };
    if r.read_ue()? != 0 || r.read_ue()? != 0 {
        return Err(unsupported("an RPU split into partitions"));
    }
    let mut pieces: [Vec<Piece>; 3] = Default::default();
    for (list, points) in pieces.iter_mut().zip(&pivots) {
        let count = points.len() - 1;
        for i in 0..count {
            list.push(read_piece(r, seq, i + 1 == count)?);
        }
    }
    let nlq = match nlq_header {
        None => None,
        Some(h) if h.method != 0 => return Err(unsupported("a non-linear quantization method")),
        Some(_) => Some([read_nlq(r, seq)?, read_nlq(r, seq)?, read_nlq(r, seq)?]),
    };
    Ok(Frame {
        vdr_rpu_id,
        mapping_color_space,
        mapping_chroma_format_idc,
        pivots,
        nlq_header,
        pieces,
        nlq,
    })
}

fn write_frame(w: &mut BitWriter, f: &Frame, seq: &Sequence) -> Result<(), Error> {
    let disagree = invalid("an RPU whose parts disagree");
    if f.nlq_header.is_some() == seq.disable_residual
        || f.nlq.is_some() != f.nlq_header.is_some()
        || f.nlq_header.is_some_and(|h| h.method != 0)
    {
        return Err(disagree);
    }
    w.ue(f.vdr_rpu_id);
    w.ue(f.mapping_color_space);
    w.ue(f.mapping_chroma_format_idc);
    for list in &f.pivots {
        let count = u64::try_from(list.len()).unwrap_or(u64::MAX);
        if !(2..=MAX_PIVOTS_MINUS2 + 2).contains(&count) {
            return Err(disagree);
        }
        w.ue(count - 2);
        for &p in list {
            w.put(u64::from(p), seq.bl_bit_depth());
        }
    }
    if let Some(h) = &f.nlq_header {
        w.put(u64::from(h.method), 3);
        write_nlq_pivots(w, seq, h.pivots);
    }
    w.ue(0);
    w.ue(0);
    for (list, points) in f.pieces.iter().zip(&f.pivots) {
        if list.len() + 1 != points.len() {
            return Err(disagree);
        }
        for (i, piece) in list.iter().enumerate() {
            write_piece(w, seq, piece, i + 2 == points.len())?;
        }
    }
    for nlq in f.nlq.iter().flatten() {
        write_nlq(w, seq, nlq);
    }
    Ok(())
}

/// `nlq_pred_pivot_value`: two values of `BL_bit_depth` bits, as observed.
fn read_nlq_pivots(r: &mut BitReader<'_>, seq: &Sequence) -> Result<[u16; 2], Error> {
    let mut pivots = [0u16; 2];
    for p in &mut pivots {
        *p = u16::try_from(r.read_bits(seq.bl_bit_depth())?).unwrap_or(0);
    }
    Ok(pivots)
}

fn write_nlq_pivots(w: &mut BitWriter, seq: &Sequence, pivots: [u16; 2]) {
    for p in pivots {
        w.put(u64::from(p), seq.bl_bit_depth());
    }
}

fn read_piece(r: &mut BitReader<'_>, seq: &Sequence, last: bool) -> Result<Piece, Error> {
    match r.read_ue()? {
        0 => {
            let order_minus1 = bounded(r.read_ue()?, 1, "a polynomial above second order")?;
            if order_minus1 == 0 && r.read_bit()? {
                let ends = if last { 2 } else { 1 };
                let values = (0..ends)
                    .map(|_| coef(r, seq, false))
                    .collect::<Result<_, _>>()?;
                return Ok(Piece::Linear(values));
            }
            let coefs = (0..usize::from(order_minus1) + 2)
                .map(|_| coef(r, seq, true))
                .collect::<Result<_, _>>()?;
            Ok(Piece::Polynomial {
                order_minus1,
                coefs,
            })
        }
        1 => {
            let order_minus1 = small(r.read_bits(2)?);
            if order_minus1 > 2 {
                return Err(invalid("a regression above third order"));
            }
            let constant = coef(r, seq, true)?;
            let mut coefs = Vec::with_capacity(usize::from(order_minus1) + 1);
            for _ in 0..=order_minus1 {
                let mut order = [Coef::default(); 7];
                for c in &mut order {
                    *c = coef(r, seq, true)?;
                }
                coefs.push(order);
            }
            Ok(Piece::Mmr {
                order_minus1,
                constant,
                coefs,
            })
        }
        _ => Err(unsupported(
            "a mapping method other than polynomial and regression",
        )),
    }
}

fn write_piece(w: &mut BitWriter, seq: &Sequence, piece: &Piece, last: bool) -> Result<(), Error> {
    let disagree = invalid("an RPU whose parts disagree");
    match piece {
        Piece::Polynomial {
            order_minus1,
            coefs,
        } => {
            if *order_minus1 > 1 || coefs.len() != usize::from(*order_minus1) + 2 {
                return Err(disagree);
            }
            w.ue(0);
            w.ue(u64::from(*order_minus1));
            if *order_minus1 == 0 {
                w.flag(false);
            }
            coefs.iter().for_each(|c| write_coef(w, seq, *c, true));
        }
        Piece::Linear(values) => {
            if values.len() != if last { 2 } else { 1 } {
                return Err(disagree);
            }
            w.ue(0);
            w.ue(0);
            w.flag(true);
            values.iter().for_each(|c| write_coef(w, seq, *c, false));
        }
        Piece::Mmr {
            order_minus1,
            constant,
            coefs,
        } => {
            if *order_minus1 > 2 || coefs.len() != usize::from(*order_minus1) + 1 {
                return Err(disagree);
            }
            w.ue(1);
            w.put(u64::from(*order_minus1), 2);
            write_coef(w, seq, *constant, true);
            for c in coefs.iter().flatten() {
                write_coef(w, seq, *c, true);
            }
        }
    }
    Ok(())
}

fn read_nlq(r: &mut BitReader<'_>, seq: &Sequence) -> Result<Nlq, Error> {
    let el_bits = u32::from(seq.el_bit_depth_minus8) + 8;
    Ok(Nlq {
        offset: u16::try_from(r.read_bits(el_bits)?).unwrap_or(0),
        vdr_in_max: coef(r, seq, false)?,
        slope: coef(r, seq, false)?,
        threshold: coef(r, seq, false)?,
    })
}

fn write_nlq(w: &mut BitWriter, seq: &Sequence, nlq: &Nlq) {
    w.put(
        u64::from(nlq.offset),
        u32::from(seq.el_bit_depth_minus8) + 8,
    );
    for c in [nlq.vdr_in_max, nlq.slope, nlq.threshold] {
        write_coef(w, seq, c, false);
    }
}

/// A coefficient: for fixed point an integer part, `se(v)` if `signed` else `ue(v)`, then the
/// fraction; for floats only the 32 bits.
fn coef(r: &mut BitReader<'_>, seq: &Sequence, signed: bool) -> Result<Coef, Error> {
    let int = match (seq.coefficient_data_type, signed) {
        (0, true) => r.read_se()?,
        (0, false) => i64::try_from(r.read_ue()?).unwrap_or(i64::MAX),
        _ => 0,
    };
    Ok(Coef {
        int,
        frac: r.read_bits(seq.fraction_bits())?,
    })
}

fn write_coef(w: &mut BitWriter, seq: &Sequence, c: Coef, signed: bool) {
    if seq.coefficient_data_type == 0 {
        if signed {
            w.se(c.int);
        } else {
            w.ue(u64::try_from(c.int).unwrap_or(0));
        }
    }
    w.put(c.frac, seq.fraction_bits());
}

fn rpu_id(id: u64) -> Result<u64, Error> {
    if id > MAX_RPU_ID {
        return Err(invalid("an RPU ID over 15"));
    }
    Ok(id)
}

fn bounded(value: u64, max: u64, what: &'static str) -> Result<u8, Error> {
    if value > max {
        return Err(invalid(what));
    }
    Ok(u8::try_from(value).unwrap_or(u8::MAX))
}

/// A field of at most 8 bits.
fn small(value: u64) -> u8 {
    u8::try_from(value).unwrap_or(u8::MAX)
}
