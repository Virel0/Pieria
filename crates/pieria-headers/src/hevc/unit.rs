//! HEVC NAL unit headers (ITU-T H.265, 7.3.1.2 and 7.4.2.2) and what their types say about a
//! picture (table 7-1).

use pieria_core::Error;

use crate::invalid;

/// A NAL unit's two-byte header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NalHeader {
    /// `nal_unit_type`, 0 to 63 (table 7-1).
    pub nal_unit_type: u8,
    /// `nuh_layer_id`: 0 for the base layer, the only one Pieria decodes.
    pub nuh_layer_id: u8,
    /// `TemporalId`: `nuh_temporal_id_plus1` − 1, the temporal sub-layer.
    pub temporal_id: u8,
}

impl NalHeader {
    /// A slice of a trailing picture that no picture of its sub-layer refers to.
    pub const TRAIL_N: u8 = 0;
    /// A slice of a trailing picture that may be referred to.
    pub const TRAIL_R: u8 = 1;
    /// RADL_N: a slice of a random access decodable leading picture.
    pub const RADL_N: u8 = 6;
    /// RADL_R.
    pub const RADL_R: u8 = 7;
    /// RASL_N: a slice of a random access skipped leading picture.
    pub const RASL_N: u8 = 8;
    /// RASL_R.
    pub const RASL_R: u8 = 9;
    /// BLA_W_LP: a broken link access picture that may have leading pictures.
    pub const BLA_W_LP: u8 = 16;
    /// BLA_W_RADL.
    pub const BLA_W_RADL: u8 = 17;
    /// BLA_N_LP.
    pub const BLA_N_LP: u8 = 18;
    /// IDR_W_RADL: an instantaneous decoding refresh picture that may have RADL pictures.
    pub const IDR_W_RADL: u8 = 19;
    /// IDR_N_LP: an IDR picture without leading pictures.
    pub const IDR_N_LP: u8 = 20;
    /// CRA_NUT: a clean random access picture.
    pub const CRA: u8 = 21;
    /// A video parameter set.
    pub const VPS: u8 = 32;
    /// A sequence parameter set.
    pub const SPS: u8 = 33;
    /// A picture parameter set.
    pub const PPS: u8 = 34;
    /// An access unit delimiter.
    pub const AUD: u8 = 35;
    /// An end of sequence.
    pub const EOS: u8 = 36;
    /// An end of bitstream.
    pub const EOB: u8 = 37;

    /// Whether the unit is a slice segment of a type H.265 defines: 0 to 9 and 16 to 21. The
    /// reserved slice types (10 to 15, 22 to 31) are to be ignored.
    pub fn is_slice(self) -> bool {
        matches!(self.nal_unit_type, 0..=9 | 16..=21)
    }

    /// Whether it is a slice of an intra random access point picture: BLA, IDR or CRA.
    pub fn is_irap(self) -> bool {
        (Self::BLA_W_LP..=Self::CRA).contains(&self.nal_unit_type)
    }

    /// Whether it is a slice of an IDR picture.
    pub fn is_idr(self) -> bool {
        matches!(self.nal_unit_type, Self::IDR_W_RADL | Self::IDR_N_LP)
    }

    /// Whether it is a slice of a BLA picture.
    pub fn is_bla(self) -> bool {
        (Self::BLA_W_LP..=Self::BLA_N_LP).contains(&self.nal_unit_type)
    }

    /// Whether it is a slice of a CRA picture.
    pub fn is_cra(self) -> bool {
        self.nal_unit_type == Self::CRA
    }

    /// Whether it is a slice of a RASL picture.
    pub fn is_rasl(self) -> bool {
        matches!(self.nal_unit_type, Self::RASL_N | Self::RASL_R)
    }

    /// Whether it is a slice of a RADL picture.
    pub fn is_radl(self) -> bool {
        matches!(self.nal_unit_type, Self::RADL_N | Self::RADL_R)
    }

    /// Whether it is a slice of a sub-layer non-reference picture: no picture of its sub-layer
    /// refers to it (the even types up to 14).
    pub fn is_sub_layer_non_reference(self) -> bool {
        self.nal_unit_type <= 14 && self.nal_unit_type.is_multiple_of(2)
    }
}

/// Reads the two-byte header at the start of `nal`. A set `forbidden_zero_bit` and a
/// `nuh_temporal_id_plus1` of 0 are refused.
pub fn nal_header(nal: &[u8]) -> Result<NalHeader, Error> {
    let [first, second, ..] = nal else {
        return Err(Error::Truncated { at: 0 });
    };
    if first & 0x80 != 0 {
        return Err(invalid("a NAL unit with its forbidden bit set"));
    }
    let temporal_id_plus1 = second & 7;
    if temporal_id_plus1 == 0 {
        return Err(invalid("a NAL unit with a temporal ID plus one of 0"));
    }
    Ok(NalHeader {
        nal_unit_type: (first >> 1) & 0x3F,
        nuh_layer_id: ((first & 1) << 5) | (second >> 3),
        temporal_id: temporal_id_plus1 - 1,
    })
}

/// The header and RBSP of a base-layer unit whose type `accept` takes, as the parameter set and
/// slice readers read them; `what` names any other type in the error.
pub(crate) fn base_layer(
    nal: &[u8],
    accept: impl Fn(u8) -> bool,
    what: &'static str,
) -> Result<(NalHeader, Vec<u8>), Error> {
    let header = nal_header(nal)?;
    if !accept(header.nal_unit_type) {
        return Err(invalid(what));
    }
    if header.nuh_layer_id != 0 {
        return Err(invalid("a NAL unit of a layer other than the base layer"));
    }
    let payload = nal.get(2..).unwrap_or(&[]);
    Ok((header, crate::nal::rbsp(payload)))
}
