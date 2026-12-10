//! A video stream's keyframes, where a copy can start, with the times they're shown. AVI stores
//! no presentation times: an H.264 keyframe that isn't IDR, or an HEVC one that may have leading
//! pictures (any but IDR and BLA pictures without them), may be shown after frames decoded
//! later, so its time is worked out from the order counts of the frames after it
//! ([`FrameOrder`]); any other keyframe is shown at its decode time.

use pieria_core::{Error, Limits, Source, read_exact_at};
use pieria_headers::nal;

use crate::{
    Avi, Entry, Format, FrameOrder, Index, Timeline, VideoCodec, is_keyframe, video_codec,
};

/// How much of a frame to read to find its first slice header: past the parameter sets and SEI
/// an encoder puts before it. A frame whose slice doesn't start within it is read whole.
const PREFIX: u64 = 4096;

/// NAL unit types (H.264, table 7-1): slices that aren't IDR, and IDR slices.
const SLICE: u8 = 1;
const IDR_SLICE: u8 = 5;

/// HEVC's NAL unit types (H.265, table 7-1) of the IRAP pictures that have no leading pictures:
/// BLA and IDR pictures shown before every picture decoded after them.
const BLA_N_LP: u8 = 18;
const IDR_N_LP: u8 = 20;

/// One keyframe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keyframe {
    /// Where its data starts in the file.
    pub offset: u64,
    /// When it's decoded, in the stream's ticks.
    pub decode: u64,
    /// When it's shown, in the stream's ticks.
    pub time: u64,
}

/// The keyframes of the video stream `stream` (its place in [`Avi::streams`]), in decode
/// order, from `index`: those it marks, or those the data shows where it doesn't say.
pub fn keyframes<S: Source + ?Sized>(
    source: &S,
    avi: &Avi,
    index: &Index,
    stream: usize,
    limits: &Limits,
) -> Result<Vec<Keyframe>, Error> {
    let (Some(s), Some(entries)) = (avi.streams.get(stream), index.streams.get(stream)) else {
        return Err(Error::Invalid {
            at: 0,
            what: "a stream the file doesn't have",
        });
    };
    let setup = match &s.format {
        Format::Video(b) => match video_codec(b.compression) {
            codec @ (VideoCodec::H264 | VideoCodec::Hevc) => Some((codec, b.extra.as_slice())),
            _ => None,
        },
        _ => None,
    };
    let mut clock = Timeline::new(s);
    let placed: Vec<(&Entry, u64)> = entries
        .iter()
        .filter_map(|e| clock.place(e.size).map(|(at, _)| (e, at)))
        .filter(|(e, _)| e.size > 0)
        .collect();
    let mut out = Vec::new();
    for (n, &(e, decode)) in placed.iter().enumerate() {
        // Only keyframes are read: those the index marks, or every frame where it doesn't say.
        // An H.264 or HEVC keyframe's first bytes tell whether it's shown when decoded.
        let start = match (e.keyframe, setup) {
            (Some(false), _) | (Some(true), None) => None,
            (_, Some((codec, _))) => Some(prefix(source, e, codec, limits)?),
            (None, None) => Some(prefix(source, e, VideoCodec::Other, limits)?),
        };
        let key = match (e.keyframe, &start) {
            (Some(k), _) => k,
            (None, Some(data)) => is_keyframe(s, data),
            (None, None) => false,
        };
        if !key {
            continue;
        }
        let time = match (setup, &start) {
            (Some((codec, setup)), Some(start)) if !shown_when_decoded(codec, start) => {
                let frames = placed.get(n..).unwrap_or_default();
                shown_at(source, codec, setup, frames, limits)?.unwrap_or(decode)
            }
            _ => decode,
        };
        out.push(Keyframe {
            offset: e.offset,
            decode,
            time,
        });
    }
    Ok(out)
}

/// The start of a frame's data, enough to reach its first slice header: HEVC's for HEVC, else
/// H.264's.
fn prefix<S: Source + ?Sized>(
    source: &S,
    e: &Entry,
    codec: VideoCodec,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let len = limits.allocation(u64::from(e.size).min(PREFIX), e.offset)?;
    let mut data = vec![0u8; len];
    read_exact_at(source, e.offset, &mut data)?;
    let sliced = match codec {
        VideoCodec::Hevc => hevc_first_slice(&data).is_some(),
        _ => first_slice(&data).is_some(),
    };
    if u64::from(e.size) > PREFIX && !sliced {
        return crate::read_chunk(source, e, limits);
    }
    Ok(data)
}

/// The type of the first slice NAL unit in `data`.
fn first_slice(data: &[u8]) -> Option<u8> {
    nal::annex_b(data)
        .iter()
        .filter_map(|u| u.first().map(|h| h & 0x1F))
        .find(|&t| t == SLICE || t == IDR_SLICE)
}

/// Whether the frame starting with `data` is an IDR picture, shown before every frame decoded
/// after it.
fn starts_idr(data: &[u8]) -> bool {
    first_slice(data) == Some(IDR_SLICE)
}

/// The type of the first HEVC slice segment NAL unit in `data` (types 0 to 31).
fn hevc_first_slice(data: &[u8]) -> Option<u8> {
    nal::annex_b(data)
        .iter()
        .filter_map(|u| u.first().map(|h| (h >> 1) & 0x3F))
        .find(|&t| t < 32)
}

/// Whether the frame of `codec` starting with `data` is shown before every frame decoded after
/// it: an H.264 IDR picture, or an HEVC IDR or BLA picture without leading pictures.
fn shown_when_decoded(codec: VideoCodec, data: &[u8]) -> bool {
    match codec {
        VideoCodec::Hevc => matches!(hevc_first_slice(data), Some(BLA_N_LP | IDR_N_LP)),
        _ => starts_idr(data),
    }
}

/// When the first of `frames` (each with its decode time) is shown, by the order counts of the
/// frames from it on, as a copy starting at it puts them out; None if it isn't out within the
/// frames a stream may reorder.
fn shown_at<S: Source + ?Sized>(
    source: &S,
    codec: VideoCodec,
    setup: &[u8],
    frames: &[(&Entry, u64)],
    limits: &Limits,
) -> Result<Option<u64>, Error> {
    let Some(&(_, first)) = frames.first() else {
        return Ok(None);
    };
    let Some(mut order) = FrameOrder::new(codec, setup, *limits) else {
        return Ok(None);
    };
    let most = order.window().saturating_mul(2).saturating_add(2);
    for &(e, decode) in frames.iter().take(most) {
        let data = prefix(source, e, codec, limits)?;
        if let Some(&(_, at)) = order.push(decode, &data).iter().find(|(d, _)| *d == first) {
            return Ok(Some(at));
        }
    }
    Ok(order
        .finish()
        .iter()
        .find(|(d, _)| *d == first)
        .map(|&(_, at)| at))
}

#[cfg(test)]
mod tests;
