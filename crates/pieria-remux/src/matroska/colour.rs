//! An MP4 video track's colour and HDR metadata as Matroska's Colour element holds them (RFC
//! 9559, section 5.1.4.1.28.18), from the atoms of its sample description:
//! - `colr` of type `nclx` or `nclc` (Apple's QuickTime File Format): H.273's primaries,
//!   transfer and matrix, and for `nclx` whether the range is full;
//! - `mdcv` and `clli`: the mastering display and content light level, laid out as H.265's SEI
//!   messages lay them out (annex D.2.28 and D.2.35), as observed in ffmpeg's files
//!   (`docs/observations/mp4-to-matroska.md`).
//!
//! Where the description has no `colr`, the stream's own colour description stands in for it,
//! as the probe reads it, so a player that trusts the container sees what the decoder will.

use pieria_headers::hdr::ContentLight;
use pieria_mkv::{Colour, Mastering};
use pieria_mp4::Entry;

/// H.273's code for "unspecified", Matroska's default for the three code points.
const UNSPECIFIED: u64 = 2;

/// Matroska's range codes.
const LIMITED: u64 = 1;
const FULL: u64 = 2;

/// The colour `entry` describes, with `stream`'s description (the probe's, from the codec's own
/// headers) standing in where `entry` has no `colr`. None where nothing is said.
pub(super) fn colour(entry: &Entry, stream: Option<&pieria_probe::Colour>) -> Option<Colour> {
    let mut c = Colour {
        matrix_coefficients: UNSPECIFIED,
        bits_per_channel: 0,
        chroma_subsampling_horz: None,
        chroma_subsampling_vert: None,
        cb_subsampling_horz: None,
        cb_subsampling_vert: None,
        chroma_siting_horz: 0,
        chroma_siting_vert: 0,
        range: 0,
        transfer_characteristics: UNSPECIFIED,
        primaries: UNSPECIFIED,
        max_cll: None,
        max_fall: None,
        mastering: None,
    };
    (
        (
            c.primaries,
            c.transfer_characteristics,
            c.matrix_coefficients,
        ),
        c.range,
    ) = codes(entry, stream);
    if let Some(l) = entry.atom(b"clli").and_then(clli) {
        c.max_cll = Some(u64::from(l.max_cll));
        c.max_fall = Some(u64::from(l.max_fall));
    }
    c.mastering = entry.atom(b"mdcv").and_then(mdcv);
    let said = (
        c.primaries,
        c.transfer_characteristics,
        c.matrix_coefficients,
    ) != (UNSPECIFIED, UNSPECIFIED, UNSPECIFIED)
        || c.range != 0
        || c.max_cll.is_some()
        || c.mastering.is_some();
    said.then_some(c)
}

/// The primaries, transfer and matrix, and Matroska's range code: `entry`'s `colr`, or the
/// stream's description where there's none.
fn codes(entry: &Entry, stream: Option<&pieria_probe::Colour>) -> ((u64, u64, u64), u64) {
    let range = |full: Option<bool>| full.map_or(0, |f| if f { FULL } else { LIMITED });
    if let Some((codes, full)) = entry.atom(b"colr").and_then(colr) {
        return (codes, range(full));
    }
    match stream {
        Some(s) => (
            (
                u64::from(s.primaries),
                u64::from(s.transfer),
                u64::from(s.matrix),
            ),
            range(s.full_range),
        ),
        None => ((UNSPECIFIED, UNSPECIFIED, UNSPECIFIED), 0),
    }
}

/// A `colr` atom's primaries, transfer and matrix, and for `nclx` whether its range is full (the
/// top bit of the byte after them). Another colour type, such as an ICC profile, says nothing
/// here.
fn colr(data: &[u8]) -> Option<((u64, u64, u64), Option<bool>)> {
    let (kind, rest) = data.split_first_chunk::<4>()?;
    let full = match kind {
        b"nclx" => Some(rest.get(6)? & 0x80 != 0),
        b"nclc" => None,
        _ => return None,
    };
    let code = |at: usize| Some(u64::from(u16_at(rest, at)?));
    Some(((code(0)?, code(2)?, code(4)?), full))
}

/// An `mdcv` atom: three primaries in green, blue, red order, then the white point, each x and y
/// in steps of 0.00002, then the peak and lowest luminances in 0.0001 cd/m2.
fn mdcv(data: &[u8]) -> Option<Mastering> {
    let step = |i: usize| Some(f64::from(u16_at(data, i * 2)?) / 50_000.0);
    let luminance = |at: usize| Some(f64::from(u32_at(data, at)?) / 10_000.0);
    Some(Mastering {
        green_x: Some(step(0)?),
        green_y: Some(step(1)?),
        blue_x: Some(step(2)?),
        blue_y: Some(step(3)?),
        red_x: Some(step(4)?),
        red_y: Some(step(5)?),
        white_x: Some(step(6)?),
        white_y: Some(step(7)?),
        luminance_max: Some(luminance(16)?),
        luminance_min: Some(luminance(20)?),
    })
}

/// A `clli` atom: the content's brightest pixel and brightest frame average, in cd/m2.
fn clli(data: &[u8]) -> Option<ContentLight> {
    Some(ContentLight {
        max_cll: u16_at(data, 0)?,
        max_fall: u16_at(data, 2)?,
    })
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at.checked_add(2)?)?.first_chunk::<2>()?;
    Some(u16::from_be_bytes(*bytes))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?.first_chunk::<4>()?;
    Some(u32::from_be_bytes(*bytes))
}

#[cfg(test)]
mod tests;
