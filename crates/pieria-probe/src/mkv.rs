//! Describing a Matroska or WebM file: its tracks with their codecs' headers, its timing, the
//! default edition's chapters, its attachments and its tags.

use pieria_core::{Error, Limits, Source};
use pieria_headers::{aac, dolby_vision, latm};
use pieria_mkv::{Interlacing, Matroska, Projection, TagValue, Track, TrackKind};
use pieria_mp4::Orientation;

use crate::bit_rates;
use crate::report::{
    Attachment, Chapter, Colour, Container, Details, DolbyVision, Hdr, Report, SCHEMA, Stream,
    Subtitle, Video,
};
use crate::{Codec, audio, video};

/// How many frames of each audio track to read, for the codecs that describe themselves only
/// in their frames.
const FRAMES: usize = 1;

/// Describes the Matroska or WebM file in `source`, within `limits`.
pub(crate) fn probe<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Report, Error> {
    let mkv = pieria_mkv::read(source, limits)?;
    // Every audio and video track's first frame: for the start time, and for the codecs that
    // describe themselves only in their frames.
    let wanted: Vec<u64> = mkv
        .tracks
        .iter()
        .filter(|t| {
            matches!(t.kind, TrackKind::Video | TrackKind::Audio) || needs_frames(&codec(t))
        })
        .map(|t| t.number)
        .collect();
    // AAC tracks get more, as whether they carry SBR may show only in their frames.
    let (aac, others): (Vec<u64>, Vec<u64>) = wanted.into_iter().partition(|&n| {
        mkv.tracks
            .iter()
            .any(|t| t.number == n && matches!(codec(t), Codec::Aac | Codec::AacLatm))
    });
    let mut frames = Vec::new();
    for (tracks, count) in [(others, FRAMES), (aac, aac::SBR_FRAMES)] {
        if !tracks.is_empty() {
            frames.extend(pieria_mkv::first_frames(
                source, &mkv, &tracks, count, limits,
            )?);
        }
    }
    let streams = mkv
        .tracks
        .iter()
        .enumerate()
        .map(|(index, t)| {
            let own: Vec<&[u8]> = frames
                .iter()
                .filter(|f| f.track == t.number)
                .map(|f| f.data.as_slice())
                .collect();
            let mut stream = stream(index, t, &own);
            stream.duration_ns = tagged_duration_ns(&mkv, t);
            if let (Details::Video(v), Some(first)) = (
                &mut stream.details,
                frames.iter().find(|f| f.track == t.number),
            ) {
                v.hdr10_plus |= crate::hdr10_plus::in_additions(t, &first.additions);
            }
            stream
        })
        .collect();
    let duration_ns = mkv.info.duration_ns;
    let scale = i64::try_from(mkv.info.timestamp_scale).unwrap_or(i64::MAX);
    let start_ns = frames
        .iter()
        .map(|f| f.timestamp.saturating_mul(scale))
        .min();
    Ok(Report {
        dts_hd_header: None,
        schema: SCHEMA,
        container: match mkv.doc_type {
            pieria_mkv::DocType::WebM => Container::WebM,
            _ => Container::Matroska,
        },
        duration_ns,
        start_ns,
        bit_rate: bit_rate(source.size(), duration_ns),
        streams,
        chapters: chapters(&mkv),
        attachments: attachments(&mkv),
        tags: crate::tags::in_lower_case(crate::tags::matroska::file_tags(&mkv, limits)?),
    })
}

/// The file's attachments, numbered on from its tracks as ffprobe numbers its streams; those of
/// the image types ffmpeg reads as pictures marked `attached_pic`, as observed
/// (`docs/observations/attachments.md`).
fn attachments(mkv: &Matroska) -> Vec<Attachment> {
    const PICTURES: [&str; 4] = ["image/jpeg", "image/png", "image/gif", "image/tiff"];
    mkv.attachments
        .iter()
        .enumerate()
        .map(|(i, a)| Attachment {
            name: a.name.clone(),
            media_type: a.media_type.clone(),
            size: a.size,
            index: mkv.tracks.len().saturating_add(i),
            attached_pic: PICTURES.contains(&a.media_type.as_str()),
        })
        .collect()
}

/// The `DURATION` tag of a tag about track `t` alone, as muxers write it: hours, minutes and
/// seconds, as in `00:23:37.083000000`.
fn tagged_duration_ns(mkv: &Matroska, t: &Track) -> Option<u64> {
    let uid = t.uid?;
    mkv.tags
        .iter()
        .filter(|tag| tag.track_uids == [uid])
        .flat_map(|tag| &tag.simple_tags)
        .filter(|s| s.name.eq_ignore_ascii_case("DURATION"))
        .find_map(|s| match &s.value {
            TagValue::String(v) => clock_ns(v),
            _ => None,
        })
}

/// `HH:MM:SS` with up to nine decimal places of a second, in nanoseconds; `None` for anything
/// else, minutes or seconds past 59 included.
pub(crate) fn clock_ns(text: &str) -> Option<u64> {
    let mut parts = text.split(':');
    let (hours, minutes, seconds) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
    let hours = number(hours)?;
    let minutes = number(minutes).filter(|m| *m < 60)?;
    let whole = number(whole).filter(|s| *s < 60)?;
    let nanos = match fraction.len() {
        0 if seconds.contains('.') => return None,
        0 => 0,
        // Nine digits or fewer, so the scale is at most 10^8 and the product fits.
        len @ 1..=9 => number(fraction)? * 10u64.pow(9 - len as u32),
        _ => return None,
    };
    hours
        .checked_mul(3600)?
        .checked_add(minutes * 60 + whole)?
        .checked_mul(1_000_000_000)?
        .checked_add(nanos)
}

/// A run of ASCII digits as a number; `None` if empty, if anything else is in it, or if it
/// doesn't fit.
fn number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Whether a codec keeps its description in its frames rather than its setup data, or may: an
/// H.264 or AV1 track's codec private data can leave its parameter sets to the frames.
fn needs_frames(codec: &Codec) -> bool {
    matches!(
        codec,
        Codec::Ac3 | Codec::Eac3 | Codec::Dts | Codec::TrueHd | Codec::H264 | Codec::Av1
    )
}

/// A track's codec: its codec ID's, AAC in LATM for an `A_MS/ACM` track whose format tag is
/// ffmpeg's for LATM, or VC-1 or MPEG-4 Part 2 for a `V_MS/VFW/FOURCC` track whose
/// `BITMAPINFOHEADER` names it.
fn codec(t: &Track) -> Codec {
    if t.codec_id == "A_MS/ACM" && latm::wave_format_config(&t.codec_private).is_some() {
        return Codec::AacLatm;
    }
    if t.codec_id == "V_MS/VFW/FOURCC"
        && let Ok(b) = pieria_avi::bitmap_info(&t.codec_private, 0)
    {
        if video::vc1_advanced(b.compression).is_some() {
            return Codec::Vc1;
        }
        if pieria_avi::video_codec(b.compression) == pieria_avi::VideoCodec::Mpeg4Part2 {
            return Codec::Mpeg4Part2;
        }
    }
    Codec::from_matroska(&t.codec_id)
}

fn stream(index: usize, t: &Track, frames: &[&[u8]]) -> Stream {
    let codec = codec(t);
    let frame = frames.first().copied();
    let details = match t.kind {
        TrackKind::Video => Details::Video(video_details(&codec, t, frame)),
        TrackKind::Audio => {
            let a = t.audio.as_ref();
            let container = audio::Container {
                sample_rate: a
                    .map(|a| a.output_sampling_frequency.unwrap_or(a.sampling_frequency))
                    .filter(|r| r.is_finite() && *r >= 1.0 && *r <= f64::from(u32::MAX))
                    .map(|r| r.round() as u32),
                channels: a.and_then(|a| u32::try_from(a.channels).ok()),
                bit_depth: a
                    .and_then(|a| a.bit_depth)
                    .and_then(|b| u8::try_from(b).ok()),
            };
            let private = t.codec_private.as_slice();
            let elements: Vec<&[u8]>;
            let (setup, frames) = match codec {
                Codec::Aac => (audio::Setup::AacConfig(private), frames),
                Codec::AacLatm => {
                    // Each block a LOAS frame, as ffmpeg writes them.
                    elements = frames
                        .iter()
                        .filter_map(|f| latm::parse_loas(f).ok().map(|l| l.element))
                        .collect();
                    let config = latm::wave_format_config(private).unwrap_or_default();
                    (audio::Setup::AacConfig(config), elements.as_slice())
                }
                Codec::Alac => (
                    pieria_alac::Config::parse(private)
                        .map_or(audio::Setup::None, audio::Setup::Alac),
                    frames,
                ),
                Codec::Opus => (audio::Setup::OpusHead(private), frames),
                Codec::Flac => (audio::Setup::FlacStream(private), frames),
                _ => (audio::Setup::None, frames),
            };
            Details::Audio(audio::audio(&codec, setup, frames, container))
        }
        TrackKind::Subtitle => Details::Subtitle(Subtitle {
            text: codec.is_text(),
        }),
        _ => Details::Other,
    };
    Stream {
        index,
        id: t.number,
        language: Some(t.language.clone()).filter(|l| !l.is_empty() && l != "und"),
        title: t.name.clone(),
        default: t.default,
        forced: t.forced,
        hearing_impaired: t.hearing_impaired,
        visual_impaired: t.visual_impaired,
        commentary: t.commentary,
        // From the track's tags, which the file holds apart.
        duration_ns: None,
        bit_rate: bit_rates::from_headers(&codec, frame, &details)
            .or_else(|| bit_rates::mpeg_frame(&codec, frame)),
        codec,
        details,
    }
}

fn video_details(codec: &Codec, t: &Track, frame: Option<&[u8]>) -> Video {
    let v = t.video.as_ref();
    let container_colour = track_colour(t);
    let facts = match codec {
        Codec::H264 => video::h264(&t.codec_private, frame),
        Codec::Hevc => video::hevc(&t.codec_private, frame),
        Codec::Av1 => video::av1(&t.codec_private, frame),
        Codec::Mpeg1Video | Codec::Mpeg2Video => {
            video::mpeg2(&[t.codec_private.as_slice(), frame.unwrap_or_default()].concat())
        }
        // Its private data may start with a `BITMAPINFOHEADER`, in which no layer header can start.
        Codec::Mpeg4Part2 => {
            video::mpeg4(&t.codec_private).or_else(|| video::mpeg4(frame.unwrap_or_default()))
        }
        Codec::Vc1 => video::vc1_bitmap(&t.codec_private),
        Codec::Vp8 => Some(video::vp8(frame)),
        Codec::Vp9 => video::vp9(frame, container_colour),
        _ => None,
    }
    .unwrap_or_default();
    let shown = v.and_then(|v| v.projection.as_ref()).and_then(orientation);
    let pixels = |p: Option<u64>| p.and_then(|p| u32::try_from(p).ok());
    let colour = merged_colour(codec, facts.colour, container_colour);
    let hdr = colour.and_then(|c| match c.transfer {
        16 => Some(Hdr::Pq),
        18 => Some(Hdr::Hlg),
        _ => None,
    });
    Video {
        width: facts
            .width
            .or(pixels(v.map(|v| v.pixel_width)))
            .unwrap_or(0),
        height: facts
            .height
            .or(pixels(v.map(|v| v.pixel_height)))
            .unwrap_or(0),
        sample_aspect_ratio: facts.sample_aspect_ratio,
        rotation: shown.map(|o| o.rotation),
        mirrored: shown.is_some_and(|o| o.mirrored),
        frame_rate: t
            .default_duration_ns
            .filter(|d| *d > 0)
            .map(|d| snap(1_000_000_000, d))
            .or(facts.frame_rate.map(|(n, d)| snap(n, d))),
        average_frame_rate: t.default_duration_ns.and_then(|d| {
            crate::rates::nearest(1_000_000_000, u128::from(d), crate::rates::MATROSKA)
        }),
        profile: facts.profile,
        profile_name: facts.profile_name,
        level: facts.level,
        bit_depth: facts.bit_depth.or(v
            .and_then(|v| v.colour.as_ref())
            .and_then(|c| u8::try_from(c.bits_per_channel).ok())
            .filter(|b| *b > 0)),
        chroma: facts.chroma,
        colour,
        hdr,
        hdr10_plus: frame.is_some_and(|f| {
            let units = crate::hdr10_plus::units(codec, &t.codec_private);
            crate::hdr10_plus::in_frame(codec, f, units)
        }),
        dolby_vision: dolby_vision_of(t),
        interlaced: facts.interlaced.or(v.and_then(|v| match v.interlacing {
            Interlacing::Interlaced => Some(true),
            Interlacing::Progressive => Some(false),
            _ => None,
        })),
        frames_only: facts.frames_only,
        parameter_sets_in_stream_only: facts.parameter_sets_in_stream_only,
        reorder_frames: facts.reorder_frames,
    }
}

/// How a track's projection shows its pictures, as ffmpeg reads and writes one
/// (`docs/observations/display-matrix.md`): a flat picture turned by its roll, after flipping it
/// left to right where its yaw is half a turn. None for any other projection, which isn't a
/// matter of turning a flat picture.
fn orientation(p: &Projection) -> Option<Orientation> {
    if p.kind != 0 || p.pitch != 0.0 || (p.yaw != 0.0 && p.yaw.abs() != 180.0) {
        return None;
    }
    // Left to right is top to bottom and half a turn.
    let (degrees, mirrored) = match p.yaw == 0.0 {
        true => (p.roll, false),
        false => (p.roll + 180.0, true),
    };
    pieria_mp4::Matrix {
        track: 0,
        values: pieria_mp4::turning(degrees, mirrored),
    }
    .orientation()
}

/// A Matroska video track's own colour description, its `Colour` element's, in H.273's code
/// points; none where it has no `Colour` element. Its range is unknown where `Range` is 0 or
/// absent, and a code past 255 is unspecified (2).
pub fn track_colour(t: &Track) -> Option<Colour> {
    let c = t.video.as_ref()?.colour.as_ref()?;
    Some(Colour {
        primaries: code(c.primaries),
        transfer: code(c.transfer_characteristics),
        matrix: code(c.matrix_coefficients),
        full_range: match c.range {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        },
    })
}

/// The stream's colour description where it gives one, else the container's. VP9's already
/// holds the container's where its frame leaves something out ([`video::vp9`]), and its range
/// always, so it stands even where every code is unspecified.
pub(crate) fn merged_colour(
    codec: &Codec,
    stream: Option<Colour>,
    container: Option<Colour>,
) -> Option<Colour> {
    let said = |c: &Colour| (c.primaries, c.transfer, c.matrix) != (2, 2, 2);
    match codec {
        Codec::Vp9 => stream.or(container),
        _ => stream.filter(said).or(container).or(stream),
    }
}

/// Dolby Vision's record from the track's block addition mappings, typed `dvcC` or `dvvC`.
fn dolby_vision_of(t: &Track) -> Option<DolbyVision> {
    let types = [*b"dvcC", *b"dvvC"].map(|b| u64::from(u32::from_be_bytes(b)));
    let mapping = t
        .block_additions
        .iter()
        .find(|a| types.contains(&a.id_type))?;
    let c = dolby_vision::parse_config(&mapping.extra_data).ok()?;
    Some(DolbyVision {
        profile: c.profile,
        level: c.level,
        compatibility: c.bl_signal_compatibility_id,
    })
}

/// The default edition's chapters (or the first edition's), leaving out hidden ones.
fn chapters(mkv: &Matroska) -> Vec<Chapter> {
    let edition = mkv
        .chapters
        .iter()
        .find(|e| e.default)
        .or(mkv.chapters.first());
    edition
        .map(|e| {
            e.chapters
                .iter()
                .filter(|c| !c.hidden)
                .map(|c| Chapter {
                    start_ns: c.start_ns,
                    end_ns: c.end_ns,
                    title: c.titles.first().map(|t| t.text.clone()),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A Matroska colour value as an H.273 code point; 2 (unspecified) if it doesn't fit.
fn code(value: u64) -> u8 {
    u8::try_from(value).unwrap_or(2)
}

/// The file's size over its duration, in bits per second.
pub(crate) fn bit_rate(size: Option<u64>, duration_ns: Option<u64>) -> Option<u64> {
    let (size, ns) = (
        u128::from(size?),
        u128::from(duration_ns.filter(|d| *d > 0)?),
    );
    u64::try_from(size * 8 * 1_000_000_000 / ns).ok()
}

/// The standard video frame rates. A frame duration in whole nanoseconds, as Matroska stores
/// it, can't give these exactly.
pub(crate) const STANDARD_RATES: [(u64, u64); 14] = [
    (12, 1),
    (15, 1),
    (24_000, 1001),
    (24, 1),
    (25, 1),
    (30_000, 1001),
    (30, 1),
    (48_000, 1001),
    (48, 1),
    (50, 1),
    (60_000, 1001),
    (60, 1),
    (100, 1),
    (120, 1),
];

/// The frame rate `n / d`, as the standard rate within 0.01% of it if there is one, else in
/// lowest terms.
pub(crate) fn snap(n: u64, d: u64) -> (u64, u64) {
    let close = STANDARD_RATES.iter().find(|&&(sn, sd)| {
        // |n/d - sn/sd| <= sn/sd / 10_000, without division.
        let (a, b) = (
            u128::from(n) * u128::from(sd),
            u128::from(sn) * u128::from(d),
        );
        a.abs_diff(b) * 10_000 <= b
    });
    close.copied().unwrap_or_else(|| reduce(n, d))
}

/// `n / d` in lowest terms.
pub(crate) fn reduce(n: u64, d: u64) -> (u64, u64) {
    let (mut a, mut b) = (n, d);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let g = a.max(1);
    (n / g, d / g)
}

#[cfg(test)]
mod tests;
