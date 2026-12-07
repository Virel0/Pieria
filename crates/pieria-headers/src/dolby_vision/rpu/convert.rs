//! Profile 7 RPUs rewritten for profile 8.1: the base layer alone, the enhancement layer
//! ignored.
//!
//! In profile 7 the picture is the base layer mapped by the prediction, plus the enhancement
//! layer's residual through the non-linear quantization (ETSI GS CCM 001, 5.4). With
//! `disable_residual_flag` set the residual is left out (5.3.2), so the non-linear quantization
//! fields go (US 10,701,399 B2 table A-1-3, US 10,587,897 B2 FIG. 6), and the enhancement layer's
//! resampling flag is cleared with it. Where the residual is always zero (a linear dead zone
//! slope and threshold of zero in every component: 5.4.3.2 then gives zero for any sample), the
//! mapped base layer is already the whole picture and the mapping is kept. Otherwise the mapping
//! was made to be corrected by the residual, and without it the base layer itself is the
//! picture, so the mapping becomes the identity: one first-order piece over the whole range,
//! coefficients 0 and 1. The display management data gets the matrices observed in profile 8.1
//! streams.

use pieria_core::Error;

use super::{Coef, Frame, Piece, Prediction, Rpu, Sequence, unsupported};

/// `YCCtoRGB_coef0` to `8` of profile 8.1 RPUs, as observed.
pub(super) const YCC_TO_RGB_81: [i16; 9] = [9574, 0, 13802, 9574, -1540, -5348, 9574, 17610, 0];
/// `YCCtoRGB_offset0` to `2` of profile 8.1 RPUs, as observed: 64/1024 and 512/1024 at 2^28.
pub(super) const YCC_TO_RGB_OFFSET_81: [u32; 3] = [1 << 24, 1 << 27, 1 << 27];
/// `RGBtoLMS_coef0` to `8` of profile 8.1 RPUs, as observed.
pub(super) const RGB_TO_LMS_81: [i16; 9] = [7222, 8771, 390, 2654, 12430, 1300, 0, 422, 15962];

/// Rewrites a stream's RPUs, in order, for profile 8.1. It keeps the sequence information in
/// force before and after the rewrite, for RPUs that don't send their own.
#[derive(Debug, Clone, Default)]
pub struct To81 {
    before: Option<Sequence>,
    after: Option<Sequence>,
}

impl To81 {
    /// A converter for a stream's first RPU.
    pub fn new() -> Self {
        Self::default()
    }

    /// Rewrites one RPU NAL unit, its 2-byte NAL header first and its emulation prevention
    /// bytes in place, and gives the new NAL unit.
    pub fn nal(&mut self, nal: &[u8]) -> Result<Vec<u8>, Error> {
        let Some((header, payload)) = nal.split_first_chunk::<2>() else {
            return Err(Error::Truncated { at: 0 });
        };
        if (header.first().copied().unwrap_or(0) >> 1) & 0x3F != super::NAL_TYPE {
            return Err(super::invalid("a NAL unit that isn't an RPU"));
        }
        let mut rpu = Rpu::parse(&crate::nal::rbsp(payload), self.before.as_ref())?;
        if let Some(s) = rpu.sequence {
            self.before = Some(s);
        }
        let seq = self.before;
        convert(&mut rpu, seq.as_ref())?;
        let rbsp = rpu.write(self.after.as_ref())?;
        if let Some(s) = rpu.sequence {
            self.after = Some(s);
        }
        let mut out = Vec::with_capacity(nal.len());
        out.extend_from_slice(header);
        out.extend_from_slice(&crate::nal::emulation_prevented(&rbsp));
        Ok(out)
    }
}

/// Rewrites `rpu` for profile 8.1; `seq` is the sequence information in force for it, as read.
pub(super) fn convert(rpu: &mut Rpu, seq: Option<&Sequence>) -> Result<(), Error> {
    let residual_used = seq.is_some_and(|s| !s.disable_residual);
    if let Some(s) = &mut rpu.sequence {
        s.el_spatial_resampling_filter = false;
        s.disable_residual = true;
    }
    if let Prediction::Sent(frame) = &mut rpu.prediction {
        let residual_zero = frame.nlq.is_none_or(|nlq| {
            nlq.iter()
                .all(|n| n.slope == Coef::default() && n.threshold == Coef::default())
        });
        if residual_used && !residual_zero {
            identity(frame, seq)?;
        }
        frame.nlq_header = None;
        frame.nlq = None;
    }
    if let Some(dm) = &mut rpu.dm {
        dm.ycc_to_rgb = YCC_TO_RGB_81;
        dm.ycc_to_rgb_offset = YCC_TO_RGB_OFFSET_81;
        dm.rgb_to_lms = RGB_TO_LMS_81;
        dm.signal_color_space = 0;
    }
    Ok(())
}

/// Makes `frame`'s mapping the identity, which needs fixed-point coefficients.
fn identity(frame: &mut Frame, seq: Option<&Sequence>) -> Result<(), Error> {
    let Some(seq) = seq else {
        return Err(super::invalid(
            "an RPU without sequence information before it",
        ));
    };
    let bits = seq.bl_bit_depth();
    if seq.coefficient_data_type != 0 {
        return Err(unsupported(
            "dropping an enhancement layer with floating-point coefficients",
        ));
    }
    let top = u16::try_from((1u32 << bits) - 1).unwrap_or(u16::MAX);
    for (pivots, pieces) in frame.pivots.iter_mut().zip(&mut frame.pieces) {
        *pivots = vec![0, top];
        *pieces = vec![Piece::Polynomial {
            order_minus1: 0,
            coefs: vec![Coef { int: 0, frac: 0 }, Coef { int: 1, frac: 0 }],
        }];
    }
    Ok(())
}
