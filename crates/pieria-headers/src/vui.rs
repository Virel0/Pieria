//! The start of the video usability information H.264 (annex E.1.1) and H.265 (annex E.2.1)
//! share: the sample aspect ratio, overscan, and the video signal type with its colour
//! description.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::{Colour, byte};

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
    Ok(match byte(r)? {
        255 => {
            let w = u16::try_from(r.read_bits(16)?).unwrap_or(0);
            let h = u16::try_from(r.read_bits(16)?).unwrap_or(0);
            (w != 0 && h != 0).then_some((w, h))
        }
        idc => TABLE.get(usize::from(idc).wrapping_sub(1)).copied(),
    })
}

#[cfg(test)]
mod tests;
