//! A track's video and audio settings (RFC 9559, sections 5.1.4.1.28 and 5.1.4.1.29).

use pieria_core::Error;

use crate::ebml::{Child, children, float, uint};
use crate::ids;

/// A video track's picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Video {
    /// Width of the coded picture, in pixels.
    pub pixel_width: u64,
    /// Height of the coded picture, in pixels.
    pub pixel_height: u64,
    /// Width to show it at, in [`Video::display_unit`]s, if it differs.
    pub display_width: Option<u64>,
    /// Height to show it at, if it differs.
    pub display_height: Option<u64>,
    /// What the display size counts: 0 pixels, 1 centimetres, 2 inches, 3 an aspect ratio.
    pub display_unit: u64,
    /// Whether the frames are interlaced.
    pub interlacing: Interlacing,
    /// How the colours are coded, if the file says.
    pub colour: Option<Colour>,
}

/// Whether a video track's frames are interlaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interlacing {
    /// The file doesn't say.
    Undetermined,
    /// Interlaced.
    Interlaced,
    /// Progressive.
    Progressive,
}

/// How a video track's colours are coded, in the code points of ITU-T H.273.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colour {
    /// Matrix coefficients (2 when unspecified).
    pub matrix_coefficients: u64,
    /// Bits per colour channel (0 when unspecified).
    pub bits_per_channel: u64,
    /// 0 unspecified, 1 broadcast (limited) range, 2 full range, 3 defined by the matrix and
    /// transfer.
    pub range: u64,
    /// Transfer characteristics: 16 is PQ (HDR10, Dolby Vision), 18 is HLG.
    pub transfer_characteristics: u64,
    /// Colour primaries: 9 is BT.2020.
    pub primaries: u64,
    /// Brightest pixel in the stream, in cd/m², if the file says.
    pub max_cll: Option<u64>,
    /// Brightest frame on average, in cd/m², if the file says.
    pub max_fall: Option<u64>,
}

/// An audio track's samples.
#[derive(Debug, Clone, PartialEq)]
pub struct Audio {
    /// Samples per second, per channel.
    pub sampling_frequency: f64,
    /// The rate the decoded audio plays at, if it differs (as with HE-AAC's doubled rate).
    pub output_sampling_frequency: Option<f64>,
    /// How many channels.
    pub channels: u64,
    /// Bits per sample, if the file says.
    pub bit_depth: Option<u64>,
}

pub(crate) fn video(body: &[u8], at: u64) -> Result<Video, Error> {
    let mut v = Video {
        pixel_width: 0,
        pixel_height: 0,
        display_width: None,
        display_height: None,
        display_unit: 0,
        interlacing: Interlacing::Undetermined,
        colour: None,
    };
    for child in children(body, at) {
        let Child { id, body: b, at } = child?;
        match id {
            ids::PIXEL_WIDTH => v.pixel_width = uint(b, at)?,
            ids::PIXEL_HEIGHT => v.pixel_height = uint(b, at)?,
            ids::DISPLAY_WIDTH => v.display_width = Some(uint(b, at)?),
            ids::DISPLAY_HEIGHT => v.display_height = Some(uint(b, at)?),
            ids::DISPLAY_UNIT => v.display_unit = uint(b, at)?,
            ids::FLAG_INTERLACED => {
                v.interlacing = match uint(b, at)? {
                    1 => Interlacing::Interlaced,
                    2 => Interlacing::Progressive,
                    _ => Interlacing::Undetermined,
                };
            }
            ids::COLOUR => v.colour = Some(colour(b, at)?),
            _ => {}
        }
    }
    if v.pixel_width == 0 || v.pixel_height == 0 {
        return Err(Error::Invalid {
            at,
            what: "a video track without a picture size",
        });
    }
    Ok(v)
}

fn colour(body: &[u8], at: u64) -> Result<Colour, Error> {
    let mut c = Colour {
        matrix_coefficients: 2,
        bits_per_channel: 0,
        range: 0,
        transfer_characteristics: 2,
        primaries: 2,
        max_cll: None,
        max_fall: None,
    };
    for child in children(body, at) {
        let Child { id, body: b, at } = child?;
        match id {
            ids::MATRIX_COEFFICIENTS => c.matrix_coefficients = uint(b, at)?,
            ids::BITS_PER_CHANNEL => c.bits_per_channel = uint(b, at)?,
            ids::RANGE => c.range = uint(b, at)?,
            ids::TRANSFER_CHARACTERISTICS => c.transfer_characteristics = uint(b, at)?,
            ids::PRIMARIES => c.primaries = uint(b, at)?,
            ids::MAX_CLL => c.max_cll = Some(uint(b, at)?),
            ids::MAX_FALL => c.max_fall = Some(uint(b, at)?),
            _ => {}
        }
    }
    Ok(c)
}

pub(crate) fn audio(body: &[u8], at: u64) -> Result<Audio, Error> {
    let mut a = Audio {
        sampling_frequency: 8000.0,
        output_sampling_frequency: None,
        channels: 1,
        bit_depth: None,
    };
    for child in children(body, at) {
        let Child { id, body: b, at } = child?;
        match id {
            ids::SAMPLING_FREQUENCY => a.sampling_frequency = float(b, at)?,
            ids::OUTPUT_SAMPLING_FREQUENCY => a.output_sampling_frequency = Some(float(b, at)?),
            ids::CHANNELS => a.channels = uint(b, at)?,
            ids::BIT_DEPTH => a.bit_depth = Some(uint(b, at)?),
            _ => {}
        }
    }
    let positive = |rate: f64| rate.is_finite() && rate > 0.0;
    if !positive(a.sampling_frequency)
        || !a.output_sampling_frequency.is_none_or(positive)
        || a.channels == 0
    {
        return Err(Error::Invalid {
            at,
            what: "an audio track with no sample rate or no channels",
        });
    }
    Ok(a)
}

#[cfg(test)]
mod tests;
