//! A video stream's keyframes, where a copy can start, with the times they're shown. AVI stores
//! no presentation times: an H.264 keyframe that isn't IDR, or an HEVC one that may have leading
//! pictures (any but IDR and BLA pictures without them), or an MPEG-4 Part 2 one, may be shown after
//! frames decoded later, so its time is worked out from the frames after it ([`FrameOrder`]); any
//! other keyframe is shown at its decode time.

use pieria_core::{Error, Limits, Source, read_exact_at};
use pieria_headers::{mpeg4, nal};

use crate::{
    Avi, Entry, Format, FrameOrder, Index, Timeline, Unpacker, VideoCodec, is_keyframe, video_codec,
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
    let ordered = match &s.format {
        Format::Video(b) => match video_codec(b.compression) {
            codec @ (VideoCodec::H264 | VideoCodec::Hevc | VideoCodec::Mpeg4Part2) => Some(codec),
            _ => None,
        },
        _ => None,
    };
    // Read only when a keyframe's time needs the order, as a copy reads them.
    let mut setup: Option<Vec<u8>> = None;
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
        let start = match (e.keyframe, ordered) {
            (Some(false), _) | (Some(true), None) => None,
            (_, Some(codec)) => Some(prefix(source, e, codec, limits)?),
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
        let time = match (ordered, &start) {
            (Some(codec), Some(start)) if !shown_when_decoded(codec, start) => {
                if setup.is_none() {
                    setup = Some(parameter_sets(source, avi, index, stream, limits)?);
                }
                let sets = setup.as_deref().unwrap_or_default();
                let frames = placed.get(n..).unwrap_or_default();
                shown_at(source, codec, sets, frames, limits)?.unwrap_or(decode)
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

/// The parameter sets an H.264 or HEVC stream's presentation order starts from, as Annex B
/// data: the stream's setup data when it holds every kind (H.264's sequence and picture
/// parameter sets, HEVC's video ones too); else the start of its first keyframe, up to its
/// first slice, where encoders that write no setup data put them; else the setup data as it is.
/// For MPEG-4 Part 2, the setup data where it holds the layer's header, else the headers before the
/// first keyframe's picture. A copy and the keyframes listed start from the same sets.
pub fn parameter_sets<S: Source + ?Sized>(
    source: &S,
    avi: &Avi,
    index: &Index,
    stream: usize,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let (Some(s), Some(entries)) = (avi.streams.get(stream), index.streams.get(stream)) else {
        return Err(Error::Invalid {
            at: 0,
            what: "a stream the file doesn't have",
        });
    };
    let Format::Video(b) = &s.format else {
        return Ok(Vec::new());
    };
    let codec = video_codec(b.compression);
    let first = || {
        let mut entries = entries.iter();
        entries.find(|e| e.size > 0 && e.keyframe != Some(false))
    };
    if codec == VideoCodec::Mpeg4Part2 {
        let mut setup = b.extra.clone();
        if mpeg4::find_layer(&setup).is_none()
            && let Some(e) = first()
        {
            setup = prefix(source, e, codec, limits)?;
            let picture = mpeg4::pictures(&setup).next();
            setup.truncate(picture.map_or(0, |(at, _)| at));
        }
        return Ok(setup);
    }
    let kinds: &[u8] = match codec {
        VideoCodec::Hevc => &[32, 33, 34],
        _ => &[7, 8],
    };
    let units = nal::annex_b(&b.extra);
    let has = |kind: u8| {
        units.iter().any(|u| {
            u.first().is_some_and(|&h| match codec {
                VideoCodec::Hevc => (h >> 1) & 0x3F == kind,
                _ => h & 0x1F == kind,
            })
        })
    };
    if kinds.iter().all(|&k| has(k)) {
        return Ok(b.extra.clone());
    }
    match first() {
        Some(e) => prefix(source, e, codec, limits),
        None => Ok(b.extra.clone()),
    }
}

/// The start of a frame's data, enough to reach its first slice header, or MPEG-4 Part 2's picture:
/// HEVC's for HEVC, else H.264's.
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
        VideoCodec::Mpeg4Part2 => mpeg4::pictures(&data).next().is_some(),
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
/// it: an H.264 IDR picture, or an HEVC IDR or BLA picture without leading pictures. MPEG-4 Part 2's
/// frames don't say.
fn shown_when_decoded(codec: VideoCodec, data: &[u8]) -> bool {
    match codec {
        VideoCodec::Hevc => matches!(hevc_first_slice(data), Some(BLA_N_LP | IDR_N_LP)),
        VideoCodec::Mpeg4Part2 => false,
        _ => starts_idr(data),
    }
}

/// The most frames read to find when an MPEG-4 Part 2 keyframe is shown: past the B-frames any
/// encoder puts between two references.
const MOST_BETWEEN: usize = 32;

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
    let mut packed = (codec == VideoCodec::Mpeg4Part2).then(|| Unpacker::new(setup));
    let most = match packed {
        // All the B-frames shown before it come first, and the stream doesn't say how many.
        Some(_) => MOST_BETWEEN,
        None => order.window().saturating_mul(2).saturating_add(2),
    };
    for &(e, decode) in frames.iter().take(most) {
        let shown = match &mut packed {
            None => order.push(decode, &prefix(source, e, codec, limits)?),
            // Its frames may lie anywhere in it.
            Some(p) => {
                let chunk = p.take(decode, crate::read_chunk(source, e, limits)?, false);
                let frames = chunk.iter();
                frames.flat_map(|f| order.push(f.decode, &f.data)).collect()
            }
        };
        if let Some(&(_, at)) = shown.iter().find(|(d, _)| *d == first) {
            return Ok(Some(at));
        }
    }
    let rest = packed.as_mut().map(Unpacker::finish).unwrap_or_default();
    let mut shown: Vec<(u64, u64)> = rest
        .iter()
        .flat_map(|f| order.push(f.decode, &f.data))
        .collect();
    shown.extend(order.finish());
    Ok(shown.iter().find(|(d, _)| *d == first).map(|&(_, at)| at))
}

#[cfg(test)]
mod tests;
