//! Describing an AVI file: each stream's codec by its code, with what the codec's own headers
//! say where Pieria reads them (H.264's and HEVC's parameter sets, MPEG-2 video's sequence
//! header, the audio codecs' setup data and first frames), and the rest from the stream's
//! header, format and video properties.

use pieria_avi::{
    BitmapInfo, Format, Index, Stream as AviStream, StreamKind, VideoCodec, WaveFormat,
};
use pieria_core::{Error, Limits, Source};
use pieria_headers::{aac, nal};

use crate::bit_rates;
use crate::mkv::{bit_rate, reduce};
use crate::report::{Container, Details, Hdr, Report, SCHEMA, Stream, Video};
use crate::{Codec, audio, video};

/// How many chunks of each audio stream to read, for the codecs that describe themselves only
/// in their frames; AAC gets more, as whether it carries SBR may show only there.
const FRAMES: usize = 1;

/// Describes the AVI file in `source`, within `limits`.
pub(crate) fn probe<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Report, Error> {
    let avi = pieria_avi::read(source, limits)?;
    let index = pieria_avi::read_index(source, &avi, limits)?;
    let mut streams = Vec::with_capacity(avi.streams.len());
    for (place, s) in avi.streams.iter().enumerate() {
        let codec = codec(s);
        let count = if codec == Codec::Aac {
            aac::SBR_FRAMES
        } else {
            FRAMES
        };
        let frames = first_chunks(source, &index, place, count, limits)?;
        let frames: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
        let codec = match codec {
            Codec::Mpeg2Video => video::mpeg_video(codec, &with_setup(s, &frames)),
            _ => codec,
        };
        let mut stream = stream(place, s, codec, &frames);
        stream.duration_ns = index
            .streams
            .get(place)
            .and_then(|entries| duration_ns(s, entries, avi.cut_short));
        streams.push(stream);
    }
    let duration_ns = streams.iter().filter_map(|s| s.duration_ns).max();
    let start_ns = avi
        .streams
        .iter()
        .filter(|s| matches!(s.kind, StreamKind::Video | StreamKind::Audio))
        .filter_map(|s| ns(u64::from(s.start), s))
        .min()
        .and_then(|ns| i64::try_from(ns).ok());
    Ok(Report {
        dts_hd_header: None,
        schema: SCHEMA,
        container: Container::Avi,
        duration_ns,
        start_ns,
        bit_rate: bit_rate(source.size(), duration_ns),
        streams,
        chapters: Vec::new(),
        attachments: Vec::new(),
        // Read for the whole file once its container is known.
        tags: std::collections::BTreeMap::new(),
    })
}

/// A video stream's setup data and first frame together.
fn with_setup(s: &AviStream, frames: &[&[u8]]) -> Vec<u8> {
    let setup = match &s.format {
        Format::Video(b) => b.extra.as_slice(),
        _ => &[],
    };
    [setup, frames.first().copied().unwrap_or_default()].concat()
}

/// The data of the first `count` chunks of stream `place` holding any.
fn first_chunks<S: Source + ?Sized>(
    source: &S,
    index: &Index,
    place: usize,
    count: usize,
    limits: &Limits,
) -> Result<Vec<Vec<u8>>, Error> {
    let entries = index
        .streams
        .get(place)
        .map(Vec::as_slice)
        .unwrap_or_default();
    entries
        .iter()
        .filter(|e| e.size > 0)
        .take(count)
        .map(|e| pieria_avi::read_chunk(source, e, limits))
        .collect()
}

/// `ticks` of the stream's clock in nanoseconds.
fn ns(ticks: u64, s: &AviStream) -> Option<u64> {
    let ns = u128::from(ticks) * u128::from(s.scale) * 1_000_000_000;
    u64::try_from(ns.checked_div(u128::from(s.rate))?).ok()
}

/// How long the stream lasts: its header's length, as ffprobe takes it, or where its chunks
/// end when the header gives none or the file is cut short of what the header says.
fn duration_ns(s: &AviStream, entries: &[pieria_avi::Entry], cut_short: bool) -> Option<u64> {
    let mut clock = pieria_avi::Timeline::new(s);
    let held = entries
        .iter()
        .filter_map(|e| clock.place(e.size))
        .map(|(at, d)| at.saturating_add(d).saturating_sub(u64::from(s.start)))
        .max();
    let length = match (s.length, held) {
        (0, held) => held?,
        (header, Some(held)) if cut_short => u64::from(header).min(held),
        (header, _) => u64::from(header),
    };
    ns(length, s).filter(|&d| d > 0)
}

/// A stream's codec: by its compression code for video, its format tag for audio, as ffprobe
/// names them in the files observed (`docs/observations/avi.md`). Others are named by their code.
pub(crate) fn codec(s: &AviStream) -> Codec {
    match &s.format {
        Format::Video(b) => match pieria_avi::video_codec(b.compression) {
            VideoCodec::H264 => Codec::H264,
            VideoCodec::Hevc => Codec::Hevc,
            VideoCodec::Mpeg4Part2 => Codec::Mpeg4Part2,
            VideoCodec::Mpeg2 => Codec::Mpeg2Video,
            _ => Codec::Other(String::from_utf8_lossy(&b.compression).into_owned()),
        },
        Format::Audio(w) => wave_codec(w),
        Format::Other(_) => Codec::Other(String::new()),
    }
}

/// An audio stream's codec, by its format tag, which ffprobe reads the same in ASF.
pub(crate) fn wave_codec(w: &WaveFormat) -> Codec {
    match w.format_tag {
        0x0001 | 0x0003 => Codec::Pcm,
        0x0050 => Codec::Mp2,
        0x0055 => Codec::Mp3,
        0x2000 => Codec::Ac3,
        0x2001 => Codec::Dts,
        0x00FF | 0x706D | 0x1600 | 0x1610 | 0xA106 | 0x4143 => Codec::Aac,
        tag => Codec::Other(format!("0x{tag:04X}")),
    }
}

fn stream(place: usize, s: &AviStream, codec: Codec, frames: &[&[u8]]) -> Stream {
    let details = match &s.format {
        Format::Video(b) => Details::Video(video_details(&codec, s, b, frames.first().copied())),
        Format::Audio(w) => Details::Audio(audio_details(&codec, w, frames)),
        Format::Other(_) => Details::Other,
    };
    let first = frames.first().copied();
    let bit_rate = bit_rates::from_headers(&codec, first, &details)
        .or_else(|| bit_rates::mpeg_frame(&codec, first))
        .or(match &s.format {
            Format::Audio(w) => Some(u64::from(w.avg_bytes_per_sec) * 8).filter(|b| *b > 0),
            _ => None,
        });
    Stream {
        index: place,
        id: place as u64,
        codec,
        language: None,
        title: s.name.clone().filter(|n| !n.is_empty()),
        // AVI has no default flag; ffprobe reports none.
        default: false,
        forced: false,
        hearing_impaired: None,
        visual_impaired: None,
        commentary: None,
        // From its header and index, once they're read.
        duration_ns: None,
        bit_rate,
        details,
    }
}

/// What an audio stream's format and first frames say of it.
pub(crate) fn audio_details(codec: &Codec, w: &WaveFormat, frames: &[&[u8]]) -> crate::Audio {
    let container = audio::Container {
        sample_rate: Some(w.samples_per_sec).filter(|&r| r > 0),
        channels: Some(u32::from(w.channels)).filter(|&c| c > 0),
        bit_depth: u8::try_from(w.bits_per_sample).ok().filter(|&b| b > 0),
    };
    let setup = match codec {
        Codec::Aac if !w.extra.is_empty() => audio::Setup::AacConfig(&w.extra),
        _ => audio::Setup::None,
    };
    audio::audio(codec, setup, frames, container)
}

/// H.264's or HEVC's sequence parameter set in the stream's setup data or first frame, in Annex
/// B's byte stream as AVI carries them.
pub(crate) fn parameter_set(
    codec: &Codec,
    extra: &[u8],
    frame: Option<&[u8]>,
) -> Option<video::Facts> {
    let units = [extra, frame.unwrap_or_default()];
    let mut units = units.iter().flat_map(|data| nal::annex_b(data));
    match codec {
        // NAL unit types 7 and 33: H.264's and HEVC's sequence parameter sets.
        Codec::H264 => video::h264_units(units),
        Codec::Hevc => units
            .find(|u| u.first().is_some_and(|h| (h >> 1) & 0x3F == 33))
            .and_then(video::hevc_sps),
        _ => None,
    }
}

fn video_details(codec: &Codec, s: &AviStream, b: &BitmapInfo, frame: Option<&[u8]>) -> Video {
    let facts = match codec {
        Codec::H264 | Codec::Hevc => parameter_set(codec, &b.extra, frame),
        Codec::Mpeg1Video | Codec::Mpeg2Video => {
            video::mpeg2(&[b.extra.as_slice(), frame.unwrap_or_default()].concat())
        }
        Codec::Mpeg4Part2 => {
            video::mpeg4(&b.extra).or_else(|| video::mpeg4(frame.unwrap_or_default()))
        }
        _ => None,
    }
    .unwrap_or_default();
    let props = s.properties;
    // The picture's shape over its size, as ffprobe takes it from the video properties.
    let container_aspect = props.and_then(|p| {
        let (across, down) = p.frame_aspect_ratio;
        let x = u64::from(across) * u64::from(p.frame_height);
        let y = u64::from(down) * u64::from(p.frame_width);
        (x > 0 && y > 0).then(|| reduce(x, y))
    });
    let pixels = |n: i32| n.checked_abs().and_then(|n| u32::try_from(n).ok());
    Video {
        width: facts.width.or(pixels(b.width)).unwrap_or(0),
        height: facts.height.or(pixels(b.height)).unwrap_or(0),
        sample_aspect_ratio: facts.sample_aspect_ratio.or(container_aspect
            .and_then(|(x, y)| Some((u32::try_from(x).ok()?, u32::try_from(y).ok()?)))),
        rotation: None,
        mirrored: false,
        frame_rate: (s.rate > 0 && s.scale > 0)
            .then(|| reduce(u64::from(s.rate), u64::from(s.scale)))
            .or(facts.frame_rate),
        average_frame_rate: crate::rates::nearest(
            u128::from(s.rate),
            u128::from(s.scale),
            crate::rates::WIDE,
        ),
        profile: facts.profile,
        profile_name: facts.profile_name,
        level: facts.level,
        bit_depth: facts.bit_depth,
        chroma: facts.chroma,
        colour: facts.colour,
        hdr: facts.colour.and_then(|c| match c.transfer {
            16 => Some(Hdr::Pq),
            18 => Some(Hdr::Hlg),
            _ => None,
        }),
        // AVI keeps H.264 and HEVC after start codes.
        hdr10_plus: frame.is_some_and(|f| {
            crate::hdr10_plus::in_frame(codec, f, crate::hdr10_plus::Units::StartCodes)
        }),
        dolby_vision: None,
        interlaced: facts
            .interlaced
            .or(props.and_then(|p| match p.fields_per_frame {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            })),
        frames_only: facts.frames_only,
        parameter_sets_in_stream_only: false,
        reorder_frames: facts.reorder_frames,
    }
}

#[cfg(test)]
mod tests;
