//! The start of the video usability information H.264 (annex E.1.1) and H.265 (annex E.2.1)
//! share: the sample aspect ratio, overscan, and the video signal type with its colour
//! description.

use std::ops::Range;

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::{Colour, byte};

/// Where a sequence parameter set says what its pictures' samples stand for, in bits from the
/// first one after the NAL unit's header, its emulation prevention bytes taken out: for a writer
/// that puts something else there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalPlace {
    /// `vui_parameters_present_flag`.
    pub present: u64,
    /// From `video_signal_type_present_flag` to the end of the chroma samples' place; none in a set
    /// without video usability information.
    pub fields: Option<Range<u64>>,
}

impl SignalPlace {
    /// The place in `rbsp`, whose `vui_parameters_present_flag` is its bit `present`.
    pub(crate) fn of(rbsp: &[u8], present: u64) -> Result<Self, Error> {
        let mut r = BitReader::new(rbsp);
        r.skip_bits(present)?;
        let fields = match r.read_bit()? {
            true => Some(signal_fields(&mut r)?),
            false => None,
        };
        Ok(Self { present, fields })
    }
}

/// The place of the video signal type and the chroma samples' place in the VUI `r` is at.
fn signal_fields(r: &mut BitReader<'_>) -> Result<Range<u64>, Error> {
    if r.read_bit()? {
        aspect_ratio(r)?;
    }
    if r.read_bit()? {
        r.skip_bits(1)?; // overscan_appropriate_flag
    }
    let start = r.position();
    if r.read_bit()? {
        r.skip_bits(4)?; // video_format, video_full_range_flag
        if r.read_bit()? {
            r.skip_bits(24)?;
        }
    }
    if r.read_bit()? {
        // The top field's place and the bottom's.
        r.read_ue()?;
        r.read_ue()?;
    }
    Ok(start..r.position())
}

/// A sample aspect ratio, as width and height.
pub(crate) type AspectRatio = (u16, u16);

/// The sample aspect ratio and colour description at the start of a VUI, stepping over the
/// overscan fields between them.
pub(crate) fn picture(
    r: &mut BitReader<'_>,
) -> Result<(Option<AspectRatio>, Option<Colour>), Error> {
    let aspect = if r.read_bit()? {
        aspect_ratio(r)?
    } else {
        None
    };
    if r.read_bit()? {
        r.skip_bits(1)?; // overscan_appropriate_flag
    }
    let mut colour = None;
    if r.read_bit()? {
        r.skip_bits(3)?; // video_format
        let full_range = r.read_bit()?;
        let (primaries, transfer, matrix) = if r.read_bit()? {
            (byte(r)?, byte(r)?, byte(r)?)
        } else {
            (2, 2, 2) // unspecified
        };
        colour = Some(Colour {
            primaries,
            transfer,
            matrix,
            full_range,
        });
    }
    Ok((aspect, colour))
}

/// The sample aspect ratio an `aspect_ratio_idc` names (table E-1 in both specifications), or
/// the one given after `Extended_SAR`; None for unspecified or reserved.
fn aspect_ratio(r: &mut BitReader<'_>) -> Result<Option<AspectRatio>, Error> {
    let idc = byte(r)?;
    let (w, h) = if idc == EXTENDED_SAR {
        (
            u16::try_from(r.read_bits(16)?).unwrap_or(0),
            u16::try_from(r.read_bits(16)?).unwrap_or(0),
        )
    } else {
        (0, 0)
    };
    Ok(sample_aspect_ratio(idc, w, h))
}

/// `aspect_ratio_idc`'s value for a ratio given as `sar_width` and `sar_height`.
pub(crate) const EXTENDED_SAR: u8 = 255;

/// The sample aspect ratio `aspect_ratio_idc` names, with `sar_width` and `sar_height` for
/// `Extended_SAR`; None for unspecified, reserved, or a ratio with a zero in it.
pub(crate) fn sample_aspect_ratio(idc: u8, sar_width: u16, sar_height: u16) -> Option<AspectRatio> {
    const TABLE: [(u16, u16); 16] = [
        (1, 1),
        (12, 11),
        (10, 11),
        (16, 11),
        (40, 33),
        (24, 11),
        (20, 11),
        (32, 11),
        (80, 33),
        (18, 11),
        (15, 11),
        (64, 33),
        (160, 99),
        (4, 3),
        (3, 2),
        (2, 1),
    ];
    match idc {
        EXTENDED_SAR => (sar_width != 0 && sar_height != 0).then_some((sar_width, sar_height)),
        idc => TABLE.get(usize::from(idc).wrapping_sub(1)).copied(),
    }
}

#[cfg(test)]
mod tests;
