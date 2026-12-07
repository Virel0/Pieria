//! Dolby Vision's reference processing unit (RPU): the metadata an HEVC stream carries in NAL
//! units of type 62 with each picture, read and written from Dolby's published patent
//! US 10,701,399 B2, annex A (the syntax and semantics of profile 7's RPU), with the presence of
//! the non-linear quantization data from US 10,587,897 B2, and the meaning of the fields from
//! ETSI GS CCM 001. What those texts leave open was observed, and
//! `docs/observations/dolby-vision-rpu.md` records how: the byte before the RPU's data, the
//! layout of `nlq_pred_pivot_value`, and the matrices a profile 8.1 RPU carries.
//!
//! Display management extension blocks, and anything after them before the CRC, are kept as bits
//! and written back unread.

use pieria_bits::BitReader;
use pieria_core::Error;

mod bits;
mod convert;
mod dm;
mod syntax;

pub use bits::RawBits;
pub use convert::To81;
pub use dm::{Dm, ExtBlock};

/// The NAL unit type of an RPU (H.265's `UNSPEC62`).
pub const NAL_TYPE: u8 = 62;
/// The NAL unit type that wraps an enhancement layer's NAL units in a single-track stream.
pub const EL_NAL_TYPE: u8 = 63;
/// The byte every RPU starts with, before `rpu_type`; observed.
pub const PREFIX: u8 = 0x19;

/// One RPU, as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rpu {
    /// `rpu_format`: bits 10 to 8 the major version, which must be 0 here.
    pub rpu_format: u16,
    /// `vdr_rpu_profile`.
    pub vdr_rpu_profile: u8,
    /// `vdr_rpu_level`.
    pub vdr_rpu_level: u8,
    /// The sequence information, where this RPU sends it.
    pub sequence: Option<Sequence>,
    /// The prediction: sent in this RPU, or taken from an earlier one.
    pub prediction: Prediction,
    /// The display management data, when sent.
    pub dm: Option<Dm>,
    /// Whatever follows the display management data before the CRC, copied unread.
    pub tail: Tail,
}

/// The sequence information an RPU may send, holding for the RPUs after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sequence {
    /// `chroma_resampling_explicit_filter_flag`.
    pub chroma_resampling_explicit_filter: bool,
    /// `coefficient_data_type`: 0 fixed point, 1 IEEE 754 single precision.
    pub coefficient_data_type: u8,
    /// `coefficient_log2_denom`: fractional bits of fixed-point coefficients, 0 to 32.
    pub coefficient_log2_denom: u8,
    /// `vdr_rpu_normalized_idc`.
    pub vdr_rpu_normalized_idc: u8,
    /// `BL_video_full_range_flag`.
    pub bl_video_full_range: bool,
    /// `BL_bit_depth_minus8`.
    pub bl_bit_depth_minus8: u8,
    /// `EL_bit_depth_minus8`.
    pub el_bit_depth_minus8: u8,
    /// `vdr_bit_depth_minus8`.
    pub vdr_bit_depth_minus8: u8,
    /// `spatial_resampling_filter_flag`.
    pub spatial_resampling_filter: bool,
    /// `reserved_zero_3bits`.
    pub reserved_zero_3bits: u8,
    /// `el_spatial_resampling_filter_flag`.
    pub el_spatial_resampling_filter: bool,
    /// `disable_residual_flag`: the enhancement layer is ignored.
    pub disable_residual: bool,
}

impl Sequence {
    /// How many bits a fixed-point coefficient's fraction takes, or a float's.
    fn fraction_bits(&self) -> u32 {
        if self.coefficient_data_type == 0 {
            u32::from(self.coefficient_log2_denom)
        } else {
            32
        }
    }

    fn bl_bit_depth(&self) -> u32 {
        u32::from(self.bl_bit_depth_minus8) + 8
    }
}

/// Where the RPU's prediction comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prediction {
    /// From the earlier RPU with this `vdr_rpu_id` (`use_prev_vdr_rpu_flag`).
    Previous(u64),
    /// Sent in this RPU.
    Sent(Box<Frame>),
}

/// A sent prediction: the frame-level header and the payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// `vdr_rpu_id`.
    pub vdr_rpu_id: u64,
    /// `mapping_color_space`.
    pub mapping_color_space: u64,
    /// `mapping_chroma_format_idc`.
    pub mapping_chroma_format_idc: u64,
    /// Each component's `pred_pivot_value`s.
    pub pivots: [Vec<u16>; 3],
    /// `nlq_method_idc` and `nlq_pred_pivot_value`, present while the residual is used.
    pub nlq_header: Option<NlqHeader>,
    /// Each component's mapping, one piece between each two pivots.
    pub pieces: [Vec<Piece>; 3],
    /// Each component's non-linear quantization parameters, present with `nlq_header`.
    pub nlq: Option<[Nlq; 3]>,
}

/// The frame header's non-linear quantization fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NlqHeader {
    /// `nlq_method_idc`: 0 is the linear dead zone.
    pub method: u8,
    /// `nlq_pred_pivot_value`, as observed.
    pub pivots: [u16; 2],
}

/// A coefficient: its integer part (absent for floats, then 0) and its fraction or float bits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Coef {
    /// The `_int` field.
    pub int: i64,
    /// The fraction, `coefficient_log2_denom` bits, or the float's 32 bits.
    pub frac: u64,
}

/// One piece of a component's mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    /// A polynomial: `poly_order_minus1` and its `poly_order_minus1 + 2` coefficients.
    Polynomial {
        /// `poly_order_minus1`, 0 or 1.
        order_minus1: u8,
        /// The coefficients, lowest order first.
        coefs: Vec<Coef>,
    },
    /// A first-order polynomial given by its end points (`linear_interp_flag`): the piece's
    /// start, and for the last piece its end too.
    Linear(Vec<Coef>),
    /// Multivariate multiple regression.
    Mmr {
        /// `mmr_order_minus1`, 0 to 2.
        order_minus1: u8,
        /// `mmr_constant`.
        constant: Coef,
        /// Seven coefficients per order.
        coefs: Vec<[Coef; 7]>,
    },
}

/// One component's non-linear quantization parameters (`rpu_data_nlq_param`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Nlq {
    /// `nlq_offset`, `EL_bit_depth` bits.
    pub offset: u16,
    /// `vdr_in_max`.
    pub vdr_in_max: Coef,
    /// `linear_deadzone_slope`.
    pub slope: Coef,
    /// `linear_deadzone_threshold`.
    pub threshold: Coef,
}

/// The bits between the display management data and the CRC.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tail {
    /// The bits, alignment included.
    pub bits: RawBits,
    /// Where in its byte the first of them sat, 0 to 7.
    pub phase: u8,
}

/// An RPU in an RBSP (the NAL unit's payload with emulation prevention removed), split into its
/// data and CRC: the prefix byte, the data, the 32-bit CRC, then `rbsp_trailing_bits` (0x80),
/// and any zero bytes after.
struct Framed<'a> {
    data: &'a [u8],
    crc: u32,
}

fn framed(rbsp: &[u8]) -> Result<Framed<'_>, Error> {
    let end = rbsp.len() - rbsp.iter().rev().take_while(|&&b| b == 0).count();
    let body = rbsp.get(..end).unwrap_or(&[]);
    let Some((&PREFIX, rest)) = body.split_first() else {
        return Err(invalid("an RPU that doesn't start with its prefix byte"));
    };
    let Some((&0x80, rest)) = rest.split_last() else {
        return Err(invalid("an RPU that doesn't end with its trailing bits"));
    };
    let (data, crc) = rest
        .split_last_chunk::<4>()
        .ok_or(Error::Truncated { at: 0 })?;
    Ok(Framed {
        data,
        crc: u32::from_be_bytes(*crc),
    })
}

impl Rpu {
    /// Reads an RPU from `rbsp`, its NAL unit's payload after the 2-byte NAL header with the
    /// emulation prevention bytes removed. `sequence` is the sequence information in force, from
    /// an earlier RPU, for an RPU that doesn't send its own. The CRC must match.
    pub fn parse(rbsp: &[u8], sequence: Option<&Sequence>) -> Result<Self, Error> {
        let framed = framed(rbsp)?;
        if pieria_bits::crc32_mpeg2(framed.data) != framed.crc {
            return Err(invalid("an RPU whose CRC doesn't match"));
        }
        let mut r = BitReader::new(framed.data);
        let rpu = syntax::read(&mut r, sequence)?;
        Ok(rpu)
    }

    /// The RPU as an RBSP: prefix, data, CRC and trailing bits. `sequence` is as for
    /// [`Rpu::parse`].
    pub fn write(&self, sequence: Option<&Sequence>) -> Result<Vec<u8>, Error> {
        let mut data = syntax::write(self, sequence)?;
        let crc = pieria_bits::crc32_mpeg2(&data);
        data.insert(0, PREFIX);
        data.extend_from_slice(&crc.to_be_bytes());
        data.push(0x80);
        Ok(data)
    }

    /// The sequence information in force for this RPU: its own, or `earlier`.
    pub fn sequence_or<'a>(&'a self, earlier: Option<&'a Sequence>) -> Option<&'a Sequence> {
        self.sequence.as_ref().or(earlier)
    }
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

#[cfg(test)]
mod tests;
