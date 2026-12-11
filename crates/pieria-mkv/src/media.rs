//! A track's video and audio settings (RFC 9559, sections 5.1.4.1.28 and 5.1.4.1.29): the
//! picture with its colour, HDR mastering metadata, stereo mode and projection, and the samples.

use pieria_core::Error;

use crate::ebml::{Child, children, float, uint};
use crate::ids;

/// A video track's picture.
#[derive(Debug, Clone, PartialEq)]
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
    /// How the views of stereo 3D video are packed into a frame: 0 mono (not stereo), 1 side by
    /// side with the left eye first, 3 top and bottom with the left eye first, and so on, as
    /// RFC 9559's StereoMode numbers them.
    pub stereo_mode: u64,
    /// How the video is projected, as for 360-degree video, or the rotation of an ordinary
    /// picture, if the file says.
    pub projection: Option<Projection>,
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

/// How a video track's colours are coded, in the code points of ITU-T H.273, with the HDR
/// metadata that goes with them (RFC 9559's Colour element).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colour {
    /// Matrix coefficients (2 when unspecified).
    pub matrix_coefficients: u64,
    /// Bits per colour channel (0 when unspecified).
    pub bits_per_channel: u64,
    /// How many pixels to drop between each kept one horizontally for the chroma channels, if
    /// the file says: 1 for 4:2:0 and 4:2:2.
    pub chroma_subsampling_horz: Option<u64>,
    /// The same vertically: 1 for 4:2:0.
    pub chroma_subsampling_vert: Option<u64>,
    /// How many pixels to drop horizontally for the Cb channel, on top of the chroma
    /// subsampling, if the file says.
    pub cb_subsampling_horz: Option<u64>,
    /// The same vertically.
    pub cb_subsampling_vert: Option<u64>,
    /// Where chroma samples sit horizontally: 0 unspecified, 1 left collocated, 2 half.
    pub chroma_siting_horz: u64,
    /// Where chroma samples sit vertically: 0 unspecified, 1 top collocated, 2 half.
    pub chroma_siting_vert: u64,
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
    /// The display the video was mastered on (SMPTE ST 2086), if the file says.
    pub mastering: Option<Mastering>,
}

/// The colour volume of the display a video was mastered on (SMPTE ST 2086), as RFC 9559's
/// MasteringMetadata gives it: CIE 1931 chromaticity coordinates, and luminance in cd/m². Each
/// is kept only where the file gives it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Mastering {
    /// Red primary, x.
    pub red_x: Option<f64>,
    /// Red primary, y.
    pub red_y: Option<f64>,
    /// Green primary, x.
    pub green_x: Option<f64>,
    /// Green primary, y.
    pub green_y: Option<f64>,
    /// Blue primary, x.
    pub blue_x: Option<f64>,
    /// Blue primary, y.
    pub blue_y: Option<f64>,
    /// White point, x.
    pub white_x: Option<f64>,
    /// White point, y.
    pub white_y: Option<f64>,
    /// Peak luminance.
    pub luminance_max: Option<f64>,
    /// Lowest luminance.
    pub luminance_min: Option<f64>,
}

/// How a video track is projected (RFC 9559's Projection element).
#[derive(Debug, Clone, PartialEq)]
pub struct Projection {
    /// 0 rectangular, 1 equirectangular, 2 cubemap, 3 mesh.
    pub kind: u64,
    /// Data the projection needs, as its type defines it; empty if none.
    pub private: Vec<u8>,
    /// Yaw rotation, in degrees.
    pub yaw: f64,
    /// Pitch rotation, in degrees.
    pub pitch: f64,
    /// Roll rotation, in degrees: a rectangular projection with a roll is a rotated picture.
    pub roll: f64,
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
        stereo_mode: 0,
        projection: None,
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
            // Not needed to read the file, so a malformed value is dropped rather than
            // failing it, as is a projection with any part malformed or out of range.
            ids::STEREO_MODE => v.stereo_mode = uint(b, at).unwrap_or(v.stereo_mode),
            ids::PROJECTION => v.projection = projection(b, at),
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
        chroma_subsampling_horz: None,
        chroma_subsampling_vert: None,
        cb_subsampling_horz: None,
        cb_subsampling_vert: None,
        chroma_siting_horz: 0,
        chroma_siting_vert: 0,
        range: 0,
        transfer_characteristics: 2,
        primaries: 2,
        max_cll: None,
        max_fall: None,
        mastering: None,
    };
    for child in children(body, at) {
        let Child { id, body: b, at } = child?;
        match id {
            ids::MATRIX_COEFFICIENTS => c.matrix_coefficients = uint(b, at)?,
            ids::BITS_PER_CHANNEL => c.bits_per_channel = uint(b, at)?,
            // Not needed to read the file, so a malformed value of these is dropped rather
            // than failing it.
            ids::CHROMA_SUBSAMPLING_HORZ => c.chroma_subsampling_horz = uint(b, at).ok(),
            ids::CHROMA_SUBSAMPLING_VERT => c.chroma_subsampling_vert = uint(b, at).ok(),
            ids::CB_SUBSAMPLING_HORZ => c.cb_subsampling_horz = uint(b, at).ok(),
            ids::CB_SUBSAMPLING_VERT => c.cb_subsampling_vert = uint(b, at).ok(),
            ids::CHROMA_SITING_HORZ => c.chroma_siting_horz = uint(b, at).unwrap_or(0),
            ids::CHROMA_SITING_VERT => c.chroma_siting_vert = uint(b, at).unwrap_or(0),
            ids::RANGE => c.range = uint(b, at)?,
            ids::TRANSFER_CHARACTERISTICS => c.transfer_characteristics = uint(b, at)?,
            ids::PRIMARIES => c.primaries = uint(b, at)?,
            ids::MAX_CLL => c.max_cll = Some(uint(b, at)?),
            ids::MAX_FALL => c.max_fall = Some(uint(b, at)?),
            ids::MASTERING_METADATA => c.mastering = mastering(b, at),
            _ => {}
        }
    }
    Ok(c)
}

/// The mastering display's values, each dropped where it's malformed or outside what RFC 9559
/// allows ([`mastering_value_ok`]); None if the element's children are cut short.
fn mastering(body: &[u8], at: u64) -> Option<Mastering> {
    let mut m = Mastering::default();
    for child in children(body, at) {
        let Child { id, body: b, at } = child.ok()?;
        let field = match id {
            ids::PRIMARY_R_CHROMATICITY_X => &mut m.red_x,
            ids::PRIMARY_R_CHROMATICITY_Y => &mut m.red_y,
            ids::PRIMARY_G_CHROMATICITY_X => &mut m.green_x,
            ids::PRIMARY_G_CHROMATICITY_Y => &mut m.green_y,
            ids::PRIMARY_B_CHROMATICITY_X => &mut m.blue_x,
            ids::PRIMARY_B_CHROMATICITY_Y => &mut m.blue_y,
            ids::WHITE_POINT_CHROMATICITY_X => &mut m.white_x,
            ids::WHITE_POINT_CHROMATICITY_Y => &mut m.white_y,
            ids::LUMINANCE_MAX => &mut m.luminance_max,
            ids::LUMINANCE_MIN => &mut m.luminance_min,
            _ => continue,
        };
        *field = float(b, at).ok().filter(|&v| mastering_value_ok(id, v));
    }
    Some(m)
}

/// Whether `value` is one RFC 9559 allows for the mastering display's element `id`: a
/// chromaticity coordinate from 0 to 1, a luminance finite and not below 0.
pub(crate) fn mastering_value_ok(id: u32, value: f64) -> bool {
    match id {
        ids::LUMINANCE_MAX | ids::LUMINANCE_MIN => value.is_finite() && value >= 0.0,
        _ => (0.0..=1.0).contains(&value),
    }
}

/// The projection; None if any part of it is malformed, or a rotation is outside what RFC 9559
/// allows ([`pose_ok`]), as a projection missing a part would turn the picture another way.
fn projection(body: &[u8], at: u64) -> Option<Projection> {
    let mut p = Projection {
        kind: 0,
        private: Vec::new(),
        yaw: 0.0,
        pitch: 0.0,
        roll: 0.0,
    };
    for child in children(body, at) {
        let Child { id, body: b, at } = child.ok()?;
        match id {
            ids::PROJECTION_TYPE => p.kind = uint(b, at).ok()?,
            ids::PROJECTION_PRIVATE => p.private = b.to_vec(),
            ids::PROJECTION_POSE_YAW => p.yaw = float(b, at).ok()?,
            ids::PROJECTION_POSE_PITCH => p.pitch = float(b, at).ok()?,
            ids::PROJECTION_POSE_ROLL => p.roll = float(b, at).ok()?,
            _ => {}
        }
    }
    let poses = [
        (ids::PROJECTION_POSE_YAW, p.yaw),
        (ids::PROJECTION_POSE_PITCH, p.pitch),
        (ids::PROJECTION_POSE_ROLL, p.roll),
    ];
    poses.into_iter().all(|(id, v)| pose_ok(id, v)).then_some(p)
}

/// Whether `degrees` is a rotation RFC 9559 allows for the projection's element `id`: a pitch
/// from -90 to 90, a yaw or roll from -180 to 180.
pub(crate) fn pose_ok(id: u32, degrees: f64) -> bool {
    match id {
        ids::PROJECTION_POSE_PITCH => (-90.0..=90.0).contains(&degrees),
        _ => (-180.0..=180.0).contains(&degrees),
    }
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
