//! A macroblock's header (H.262 6.2.5): its type, prediction type, DCT type, quantiser,
//! motion vectors and coded block pattern, and the state a slice keeps from one macroblock to
//! the next (the quantiser, DC predictors and motion vector predictors).

use crate::bits::Bits;
use crate::block::{Block, Corrupt};
use crate::frame::{Params, Refs};
use crate::headers::{ChromaFormat, PictureType};
use crate::motion::{self, Motion, Predictors, Vectors};
use crate::tables::{BACKWARD, FORWARD, INTRA, MbType, PATTERN, QUANT, Tables};

/// What decoding a picture's slices shares.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ctx<'a> {
    pub(crate) p: &'a Params,
    pub(crate) refs: Refs<'a>,
    pub(crate) t: &'a Tables,
}

/// A macroblock's header, as read or, for a skipped one, as 7.6.6 implies.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mb {
    pub(crate) kind: MbType,
    pub(crate) motion: Motion,
    /// `dct_type`: the luma blocks (and 4:2:2's chroma blocks) hold a field's lines each.
    pub(crate) field_dct: bool,
    pub(crate) vectors: Vectors,
    /// The coded blocks: bit i for block i.
    pub(crate) coded: u16,
}

/// What a slice carries from macroblock to macroblock.
#[derive(Debug, Clone)]
pub(crate) struct State {
    /// `quantiser_scale_code`.
    pub(crate) scale_code: u8,
    /// `dct_dc_pred[cc]`.
    pub(crate) dc: [i32; 3],
    pub(crate) pmv: Predictors,
    /// The previous macroblock's prediction directions, which a skipped one in a B-picture
    /// takes, and whether it was intra, after which none may be skipped.
    pub(crate) previous: MbType,
    /// Scratch for a block's coefficients and samples.
    pub(crate) block: Block,
    pub(crate) samples: [i32; 64],
}

impl State {
    /// The state at the start of a slice (7.2.1, 7.6.3.4).
    pub(crate) fn new(scale_code: u8, p: &Params) -> Self {
        Self {
            scale_code,
            dc: [dc_reset(p); 3],
            pmv: Predictors::default(),
            previous: 0,
            block: Block::default(),
            samples: [0; 64],
        }
    }
}

/// The DC predictors' reset value (Table 7-2).
pub(crate) fn dc_reset(p: &Params) -> i32 {
    128 << p.coding.intra_dc_precision
}

/// Reads a macroblock's header after its address increment (6.2.5).
pub(crate) fn header(bits: &mut Bits<'_>, ctx: &Ctx<'_>, st: &mut State) -> Result<Mb, Corrupt> {
    let (p, t) = (ctx.p, ctx.t);
    let table = match p.kind {
        PictureType::I => &t.mb_type[0],
        PictureType::P => &t.mb_type[1],
        PictureType::B => &t.mb_type[2],
    };
    let mut kind = table.read(bits).ok_or(Corrupt)?;
    let frame = p.frame();
    let fpfd = p.coding.frame_pred_frame_dct;
    let intra = kind & INTRA != 0;
    let motion = motion_type(bits, kind, frame, fpfd)?;
    if motion == Motion::Dual && (p.kind != PictureType::P || kind & BACKWARD != 0) {
        return Err(Corrupt);
    }
    let field_dct = frame && !fpfd && (intra || kind & PATTERN != 0) && bits.bit();
    if kind & QUANT != 0 {
        st.scale_code = bits.read(5) as u8;
        if st.scale_code == 0 {
            return Err(Corrupt);
        }
    }
    let mut vectors = Vectors::default();
    let cmv = intra && p.coding.concealment_motion_vectors;
    vectors_of(bits, ctx, st, kind, motion, cmv, &mut vectors)?;
    whole_samples(p, &mut vectors);
    if cmv {
        bits.skip(1); // marker bit
    }
    let coded = if kind & PATTERN != 0 {
        pattern(bits, t, p.chroma)?
    } else if intra {
        0xFF
    } else {
        0
    };
    if intra {
        if !cmv {
            st.pmv = Predictors::default();
        }
    } else {
        st.dc = [dc_reset(p); 3];
        if p.kind == PictureType::P && kind & FORWARD == 0 {
            // No motion compensation in a P-picture: a zero vector from the same parity
            // (7.6.3.5), with the predictors reset.
            st.pmv = Predictors::default();
            vectors.select = [[p.coding.structure.parity() == 1; 2]; 2];
            kind |= FORWARD;
        }
    }
    st.previous = kind;
    Ok(Mb {
        kind,
        motion,
        field_dct,
        vectors,
        coded,
    })
}

/// `frame_motion_type` or `field_motion_type`, or what it is taken to be where it isn't sent.
fn motion_type(
    bits: &mut Bits<'_>,
    kind: MbType,
    frame: bool,
    fpfd: bool,
) -> Result<Motion, Corrupt> {
    if kind & (FORWARD | BACKWARD) == 0 {
        return Ok(if frame { Motion::Frame } else { Motion::Field });
    }
    if frame && fpfd {
        return Ok(Motion::Frame);
    }
    match (frame, bits.read(2)) {
        (true, 1) => Ok(Motion::Field),
        (true, 2) => Ok(Motion::Frame),
        (false, 1) => Ok(Motion::Field),
        (false, 2) => Ok(Motion::Half),
        (_, 3) => Ok(Motion::Dual),
        _ => Err(Corrupt),
    }
}

/// Reads the forward and backward vectors, or an intra macroblock's concealment vectors.
fn vectors_of(
    bits: &mut Bits<'_>,
    ctx: &Ctx<'_>,
    st: &mut State,
    kind: MbType,
    motion: Motion,
    cmv: bool,
    vectors: &mut Vectors,
) -> Result<(), Corrupt> {
    let c = &ctx.p.coding;
    let pic = motion::Picture {
        f_code: c.f_code,
        frame: ctx.p.frame(),
    };
    if kind & FORWARD != 0 || cmv {
        let dmv = motion::read(bits, ctx.t, &pic, motion, 0, &mut st.pmv, vectors)?;
        if motion == Motion::Dual {
            let parity = c.structure.parity();
            motion::dual_prime(vectors, dmv, pic.frame, c.top_field_first, parity);
        }
    }
    if kind & BACKWARD != 0 {
        motion::read(bits, ctx.t, &pic, motion, 1, &mut st.pmv, vectors)?;
    }
    Ok(())
}

/// Puts MPEG-1's vectors that are in whole samples in half ones, as the prediction takes them; the
/// predictors stay as coded (D.9.7).
fn whole_samples(p: &Params, vectors: &mut Vectors) {
    let [first, ..] = &mut vectors.v;
    for (v, full) in first.iter_mut().zip(p.mpeg1.unwrap_or_default()) {
        if full {
            *v = v.map(|c| 2 * c);
        }
    }
}

/// The coded blocks from `coded_block_pattern` (6.3.17.4): bit i for block i.
fn pattern(bits: &mut Bits<'_>, t: &Tables, chroma: ChromaFormat) -> Result<u16, Corrupt> {
    let cbp = u16::from(t.pattern.read(bits).ok_or(Corrupt)?);
    // Block i is coded where bit 5 - i of the 4:2:0 pattern is set.
    let mut coded = (0..6).fold(0, |m, i| m | (((cbp >> (5 - i)) & 1) << i));
    if chroma == ChromaFormat::Yuv422 {
        let more = bits.read(2) as u16;
        coded |= ((more >> 1) & 1) << 6 | (more & 1) << 7;
    }
    Ok(coded)
}

/// The header a skipped macroblock is taken to have (7.6.6), with the state updated as one
/// is; an error where none may be skipped.
pub(crate) fn skipped(ctx: &Ctx<'_>, st: &mut State) -> Result<Mb, Corrupt> {
    let p = ctx.p;
    st.dc = [dc_reset(p); 3];
    let parity = p.coding.structure.parity() == 1;
    let motion = if p.frame() {
        Motion::Frame
    } else {
        Motion::Field
    };
    let mut vectors = Vectors {
        select: [[parity; 2]; 2],
        ..Vectors::default()
    };
    let kind = match p.kind {
        PictureType::I => return Err(Corrupt),
        PictureType::P => {
            st.pmv = Predictors::default();
            FORWARD
        }
        PictureType::B => {
            if st.previous & INTRA != 0 || st.previous & (FORWARD | BACKWARD) == 0 {
                return Err(Corrupt);
            }
            vectors.v[0] = st.pmv[0];
            whole_samples(p, &mut vectors);
            st.previous & (FORWARD | BACKWARD)
        }
    };
    Ok(Mb {
        kind,
        motion,
        field_dct: false,
        vectors,
        coded: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headers::{Coding, Matrices, Structure};
    use crate::tables::TABLES;

    /// A skipped macroblock moves as the one before it did, whose vectors were in whole samples.
    #[test]
    fn a_skipped_mpeg1_macroblock_moves_by_whole_samples_too() {
        let p = Params {
            kind: PictureType::B,
            coding: Coding::concealing(Structure::Frame),
            chroma: ChromaFormat::Yuv420,
            matrices: Matrices::default(),
            mb_width: 2,
            mb_rows: 2,
            second_field: false,
            extended_rows: false,
            mpeg1: Some([true, false]),
        };
        let ctx = Ctx {
            p: &p,
            refs: Refs::default(),
            t: &TABLES,
        };
        let mut st = State::new(1, &p);
        st.previous = FORWARD | BACKWARD;
        st.pmv = [[[3, -2], [5, 7]]; 2];
        let mb = skipped(&ctx, &mut st).unwrap();
        assert_eq!(mb.vectors.v[0], [[6, -4], [5, 7]]);
        assert_eq!(st.pmv[0], [[3, -2], [5, 7]], "kept as coded");
    }
}
