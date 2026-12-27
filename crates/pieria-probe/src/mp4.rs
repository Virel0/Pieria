//! Describing an MP4 or QuickTime file: its tracks with their codecs' headers, its timing and
//! its chapter list.
//!
//! The atoms a sample description carries besides a codec's own (`colr`, `pasp`, `fiel`) are
//! read as Apple's QuickTime File Format documents them.

use pieria_core::{Error, Limits, Source, read_exact_at};
use pieria_headers::{aac, av1, config, dolby_vision, esds};
use pieria_mp4::{Entry, EntryKind, Movie, Track};

use crate::mkv::{bit_rate, snap};
use crate::report::{
    Colour, Container, Details, DolbyVision, Hdr, Report, SCHEMA, Stream, Subtitle, Video,
};
use crate::{Codec, audio, bit_rates, hdr10_plus, video};
use atoms::{colr, fiel, pasp, vpcc, with_vpcc};
use timing::Timing;

/// The most bytes of a first sample read, for the codecs that describe themselves only in
/// their frames. A first frame of any of them fits well within it.
const MAX_SAMPLE: u32 = 1 << 20;

/// The most bytes of an H.264 or HEVC track's first sample read for its SEI messages, which
/// come before its picture's data.
const SAMPLE_START: u32 = 64 * 1024;

/// Describes the MP4 or QuickTime file in `source`, within `limits`.
pub(crate) fn probe<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Report, Error> {
    let movie = pieria_mp4::read(source, limits)?;
    let chapter_track = chapters::chapter_track(&movie);
    let timings = timing::timings(source, &movie, limits)?;
    let mut streams = Vec::with_capacity(movie.tracks.len());
    for (index, (t, timing)) in movie.tracks.iter().zip(&timings).enumerate() {
        let entry = t.entries.first();
        let codec = entry.map_or(Codec::Other(String::new()), |e| {
            Codec::from_mp4(e.format.bytes(), object_type(e))
        });
        let frames = match entry {
            Some(_) if codec == Codec::Aac => first_samples(source, t, aac::SBR_FRAMES, limits)?,
            Some(e) if needs_frame(&codec, e) => {
                first_sample(source, timing, limits)?.into_iter().collect()
            }
            // The SEI messages before the first frame's picture, for HDR10+; AV1's whole first
            // frame, whose OBUs can't be split once one is cut off.
            Some(_) if matches!(codec, Codec::H264 | Codec::Hevc) => {
                sample_start(source, timing, limits)?.into_iter().collect()
            }
            Some(_) if codec == Codec::Av1 => {
                first_sample(source, timing, limits)?.into_iter().collect()
            }
            _ => Vec::new(),
        };
        let frames: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
        let mut stream = stream(index, t, timing, entry, codec, &frames);
        stream.duration_ns = timing::track_duration_ns(&movie, t, timing);
        // ffprobe takes AC-3's, E-AC-3's and DTS's from their frames, the rest from the samples.
        stream.bit_rate = match &stream.codec {
            // PCM's is its rate times channels times depth, whatever its sample sizes say, as
            // a QuickTime file may give each sample's size as 1.
            Codec::Ac3 | Codec::Eac3 | Codec::Dts | Codec::Pcm => {
                bit_rates::from_headers(&stream.codec, frames.first().copied(), &stream.details)
            }
            // A track without samples, as in an initialization segment: its `esds`'s average.
            _ if timing.ticks == 0 => entry
                .and_then(|e| esds::parse_esds(e.atom(b"esds")?).ok())
                .map(|d| u64::from(d.avg_bit_rate))
                .filter(|b| *b > 0),
            // A fragmented file's over all its samples' durations, to the nearest; another's
            // over its media header's duration, or where the samples end if that's sooner,
            // rounded down, as observed.
            _ if movie.fragmented => bit_rates::over(timing.bytes, timing.ticks, t.timescale, true),
            _ => {
                let ticks = u128::from(t.media_duration).min(timing.ticks);
                bit_rates::over(timing.bytes, ticks, t.timescale, false)
            }
        };
        // A chapter list's text track is data, not subtitles.
        if chapter_track.is_some_and(|c| c.id == t.id) {
            stream.details = Details::Other;
        }
        streams.push(stream);
    }
    for labels in pieria_mp4::labels(source, limits)? {
        if let Some(s) = streams.iter_mut().find(|s| s.id == u64::from(labels.track)) {
            label(s, &labels);
        }
    }
    let duration_ns = duration_ns(&movie, &timings);
    let start_ns = movie
        .tracks
        .iter()
        .zip(&timings)
        .filter(|(t, _)| matches!(&t.handler.bytes(), b"vide" | b"soun"))
        .filter_map(|(t, timing)| track_start(&movie, t, timing))
        .min();
    Ok(Report {
        dts_hd_header: None,
        schema: SCHEMA,
        container: match movie.major_brand.map(|b| b.bytes()) {
            Some(brand) if &brand != b"qt  " => Container::Mp4,
            _ => Container::QuickTime,
        },
        duration_ns,
        start_ns,
        bit_rate: bit_rate(source.size(), duration_ns),
        streams,
        chapters: match chapter_track {
            Some(t) => chapters::chapters(source, t, limits)?,
            None => chapters::nero(source, limits, duration_ns)?,
        },
        attachments: crate::tags::pictures::attachments(source, limits, movie.tracks.len())?,
        // Read for the whole file once its container is known.
        tags: std::collections::BTreeMap::new(),
    })
}

/// The movie's duration in nanoseconds: its header's, or, in a fragmented file, where its
/// longest track's samples end in decode time if that's later, as the header may count only
/// the samples in the movie atom, or none.
fn duration_ns(movie: &Movie, timings: &[Timing]) -> Option<u64> {
    let ns = |ticks: u64, scale: u32| {
        (ticks > 0 && scale > 0)
            .then(|| u64::try_from(u128::from(ticks) * 1_000_000_000 / u128::from(scale)).ok())
            .flatten()
    };
    let header = ns(movie.duration, movie.timescale);
    if !movie.fragmented {
        return header;
    }
    let tracks = movie
        .tracks
        .iter()
        .zip(timings)
        .filter_map(|(t, timing)| ns(timing.end, t.timescale))
        .max();
    header.max(tracks)
}

/// When a track starts on the movie's timeline, in nanoseconds, as Apple's QuickTime File
/// Format describes edit lists: after its leading empty edits, at the first edit's media time.
/// Samples before that time aren't shown; a first sample shown after it starts the track that
/// much later. Without an edit list, at its earliest sample's time.
fn track_start(movie: &Movie, t: &Track, timing: &Timing) -> Option<i64> {
    let earliest = timing.earliest?;
    let empty: u64 = t
        .edits
        .iter()
        .take_while(|e| e.media_time.is_none())
        .map(|e| e.duration)
        .fold(0, u64::saturating_add);
    let media_time = t
        .edits
        .iter()
        .find_map(|e| e.media_time)
        .map_or(0, |m| i64::try_from(m).unwrap_or(i64::MAX));
    let ns = |ticks: i128, scale: u32| {
        i64::try_from(ticks * 1_000_000_000 / i128::from(scale.max(1))).unwrap_or(i64::MAX)
    };
    let late = (i128::from(earliest) - i128::from(media_time)).max(0);
    Some(ns(i128::from(empty), movie.timescale).saturating_add(ns(late, t.timescale)))
}

/// The object type in an `mp4a`, `mp4v` or `mp4s` description's `esds`.
fn object_type(e: &Entry) -> Option<u8> {
    matches!(&e.format.bytes(), b"mp4a" | b"mp4v" | b"mp4s")
        .then(|| esds::parse_esds(e.atom(b"esds")?).ok())
        .flatten()
        .map(|d| d.object_type)
}

/// Whether a codec's description is only in its frames, or AV1's record leaves its sequence
/// header to them.
fn needs_frame(codec: &Codec, e: &Entry) -> bool {
    match codec {
        // AC-3's and E-AC-3's bit rates are in their frames.
        Codec::Ac3 | Codec::Eac3 | Codec::Dts | Codec::TrueHd | Codec::Mpeg2Video => true,
        // A record with no parameter sets leaves them to the first frame.
        Codec::H264 => e
            .atom(b"avcC")
            .and_then(|r| config::parse_avc_config(r).ok())
            .is_some_and(|c| c.sps.is_empty()),
        Codec::Hevc => e
            .atom(b"hvcC")
            .and_then(|r| config::parse_hevc_config(r).ok())
            .is_some_and(|c| c.units(33).next().is_none()),
        // AV1's record may hold OBUs other than the sequence header, or none.
        Codec::Av1 => e.atom(b"av1C").is_none_or(|r| {
            av1::parse_av1_config(r)
                .ok()
                .is_none_or(|c| !matches!(av1::find_sequence_header(&c.config_obus), Ok(Some(_))))
        }),
        // VP9's bit depth and colour are in its key frames.
        Codec::Vp9 => true,
        _ => false,
    }
}

/// The track's first `count` samples from its sample tables, each of a sensible size. A
/// fragmented track's fragments aren't read for this.
fn first_samples<S: Source + ?Sized>(
    source: &S,
    t: &Track,
    count: usize,
    limits: &Limits,
) -> Result<Vec<Vec<u8>>, Error> {
    let mut out = Vec::new();
    for sample in pieria_mp4::samples(&t.sample_tables)?.take(count) {
        let sample = sample?;
        if sample.size == 0 || sample.size > MAX_SAMPLE {
            break;
        }
        let mut data = vec![0; limits.allocation(u64::from(sample.size), sample.offset)?];
        read_exact_at(source, sample.offset, &mut data)?;
        out.push(data);
    }
    Ok(out)
}

/// The track's first sample, from its tables or its first fragment, if it has one of a
/// sensible size.
fn first_sample<S: Source + ?Sized>(
    source: &S,
    timing: &Timing,
    limits: &Limits,
) -> Result<Option<Vec<u8>>, Error> {
    let Some((offset, size)) = timing.first else {
        return Ok(None);
    };
    if size == 0 || size > MAX_SAMPLE {
        return Ok(None);
    }
    let mut data = vec![0; limits.allocation(u64::from(size), offset)?];
    read_exact_at(source, offset, &mut data)?;
    Ok(Some(data))
}

/// The first [`SAMPLE_START`] bytes of the track's first sample, from its tables or its first
/// fragment, or all of it if it's shorter.
fn sample_start<S: Source + ?Sized>(
    source: &S,
    timing: &Timing,
    limits: &Limits,
) -> Result<Option<Vec<u8>>, Error> {
    let Some((offset, size)) = timing.first else {
        return Ok(None);
    };
    let size = size.min(SAMPLE_START);
    if size == 0 {
        return Ok(None);
    }
    let mut data = vec![0; limits.allocation(u64::from(size), offset)?];
    read_exact_at(source, offset, &mut data)?;
    Ok(Some(data))
}

fn stream(
    index: usize,
    t: &Track,
    timing: &Timing,
    entry: Option<&Entry>,
    codec: Codec,
    frames: &[&[u8]],
) -> Stream {
    let frame = frames.first().copied();
    let details = match (&t.handler.bytes(), entry) {
        (b"vide", Some(e)) => Details::Video(video_details(&codec, t, timing, e, frame)),
        (b"soun", Some(e)) => Details::Audio(audio_details(&codec, t, e, frames)),
        (b"sbtl" | b"text" | b"subt" | b"subp", _) => Details::Subtitle(Subtitle {
            text: codec.is_text(),
        }),
        _ => Details::Other,
    };
    Stream {
        index,
        id: u64::from(t.id),
        codec,
        language: language(t),
        title: None,
        default: t.enabled,
        forced: false,
        hearing_impaired: None,
        visual_impaired: None,
        commentary: None,
        // From the track's edits or media header, once the movie's time scale is at hand.
        duration_ns: None,
        bit_rate: None,
        details,
    }
}

/// The role scheme of MPEG-DASH, which ffmpeg's writer gives its `kind` atoms.
const DASH_ROLE: &str = "urn:mpeg:dash:role:2011";

/// A stream's name and roles from its track's user data, as ffmpeg writes them and ffprobe reads
/// them (`docs/observations/mp4-track-labels.md`): `forced-subtitle` forced, `commentary`,
/// `caption` for the hard of hearing and `description` for the visually impaired. A role the
/// track doesn't name stays unknown.
fn label(s: &mut Stream, labels: &pieria_mp4::Labels) {
    s.title.clone_from(&labels.name);
    let has = |role: &str| {
        labels
            .kinds
            .iter()
            .any(|(scheme, value)| scheme == DASH_ROLE && value == role)
    };
    s.forced = has("forced-subtitle");
    let role = |role: &str| has(role).then_some(true);
    s.commentary = role("commentary");
    s.hearing_impaired = role("caption");
    s.visual_impaired = role("description");
}

/// The extended language tag if the track has one, else its ISO 639-2 code, Macintosh codes
/// included.
fn language(t: &Track) -> Option<String> {
    t.language_tag
        .clone()
        .or(t.language.iso639().map(str::to_owned))
        .filter(|l| !l.is_empty() && l != "und")
}

fn audio_details(codec: &Codec, t: &Track, e: &Entry, frames: &[&[u8]]) -> crate::Audio {
    let aac_config = match codec {
        Codec::Aac => e
            .atom(b"esds")
            .and_then(|d| esds::parse_esds(d).ok()?.decoder_specific_info),
        _ => None,
    };
    let setup = match aac_config.as_deref() {
        Some(c) => audio::Setup::AacConfig(c),
        None => setup_atom(codec, e).unwrap_or(audio::Setup::None),
    };
    let (channels, sample_size, sample_rate) = match e.kind {
        EntryKind::Audio {
            channels,
            sample_size,
            sample_rate,
        } => (channels, sample_size, sample_rate),
        _ => (0, 0, 0),
    };
    // A rate above 65,535 Hz doesn't fit the entry's field; the media's time scale gives it.
    let rate = if sample_rate == 0 {
        t.timescale
    } else {
        sample_rate
    };
    // The entry's channel count isn't used for codecs whose own headers give theirs: AC-3's
    // carriage says to ignore it, and AAC files were seen giving 2 for 5.1 and 7.1.
    let own_channels = matches!(
        codec,
        Codec::Aac
            | Codec::Ac3
            | Codec::Eac3
            | Codec::Dts
            | Codec::DtsUhd
            | Codec::TrueHd
            | Codec::Opus
            | Codec::Flac
    );
    let container = audio::Container {
        sample_rate: (rate > 0).then_some(rate),
        channels: (channels > 0 && !own_channels).then_some(u32::from(channels)),
        bit_depth: format_bits(e).or(u8::try_from(sample_size).ok().filter(|b| *b > 0)),
    };
    audio::audio(codec, setup, frames, container)
}

/// The bits per sample QuickTime's uncompressed formats are named for, in Apple's table of
/// sound formats. A version 1 description's sample size isn't meaningful for these.
fn format_bits(e: &Entry) -> Option<u8> {
    match &e.format.bytes() {
        b"in24" => Some(24),
        b"in32" | b"fl32" => Some(32),
        b"fl64" => Some(64),
        _ => None,
    }
}

/// The codec's own setup atom in the description, for the codecs that have one.
fn setup_atom<'a>(codec: &Codec, e: &'a Entry) -> Option<audio::Setup<'a>> {
    Some(match codec {
        Codec::Ac3 => audio::Setup::Dac3(e.atom(b"dac3")?),
        Codec::Eac3 => audio::Setup::Dec3(e.atom(b"dec3")?),
        Codec::DtsUhd => audio::Setup::Udts(e.atom(b"udts")?),
        Codec::Opus => audio::Setup::Dops(e.atom(b"dOps")?),
        Codec::Alac => audio::Setup::Alac(pieria_alac::Config::from_atom(e.atom(b"alac")?).ok()?),
        Codec::Flac => audio::Setup::Dfla(e.atom(b"dfLa")?),
        _ => return None,
    })
}

/// An MP4 or QuickTime sample entry's own colour description, its `colr` atom's (`nclx` or
/// `nclc`), else what VP9's `vpcC` specifies, in H.273's code points; none where it has none of
/// those. The range is `vpcC`'s, as `colr`'s isn't read.
pub fn entry_colour(e: &Entry) -> Option<Colour> {
    with_vpcc(e.atom(b"colr").and_then(colr), vpcc(e))
}

fn video_details(
    codec: &Codec,
    t: &Track,
    timing: &Timing,
    e: &Entry,
    frame: Option<&[u8]>,
) -> Video {
    let record = |kind| e.atom(kind).unwrap_or_default();
    let facts = match codec {
        Codec::H264 => video::h264(record(b"avcC"), frame),
        Codec::Hevc => video::hevc(record(b"hvcC"), frame),
        Codec::Av1 => video::av1(record(b"av1C"), frame),
        Codec::Vp9 => {
            video::vp9(frame, entry_colour(e)).or_else(|| vpcc(e).as_ref().map(video::vp9_config))
        }
        Codec::Mpeg2Video => {
            let setup = e
                .atom(b"esds")
                .and_then(|d| esds::parse_esds(d).ok()?.decoder_specific_info)
                .unwrap_or_default();
            video::mpeg2(&[setup.as_slice(), frame.unwrap_or_default()].concat())
        }
        _ => None,
    }
    .unwrap_or_default();
    let (entry_width, entry_height) = match e.kind {
        EntryKind::Video { width, height, .. } => (u32::from(width), u32::from(height)),
        _ => (0, 0),
    };
    let colour = crate::mkv::merged_colour(codec, facts.colour, entry_colour(e));
    let hdr = colour.and_then(|c| match c.transfer {
        16 => Some(Hdr::Pq),
        18 => Some(Hdr::Hlg),
        _ => None,
    });
    let nonzero = |n: u32| (n > 0).then_some(n);
    Video {
        width: facts
            .width
            .or(nonzero(entry_width))
            .or(nonzero(t.width))
            .unwrap_or(0),
        height: facts
            .height
            .or(nonzero(entry_height))
            .or(nonzero(t.height))
            .unwrap_or(0),
        sample_aspect_ratio: facts.sample_aspect_ratio.or(e.atom(b"pasp").and_then(pasp)),
        frame_rate: frame_rate(t, timing).or(facts.frame_rate.map(|(n, d)| snap(n, d))),
        average_frame_rate: crate::rates::nearest(
            u128::from(timing.samples) * u128::from(t.timescale),
            timing.ticks,
            crate::rates::WIDE,
        ),
        profile: facts.profile,
        profile_name: facts.profile_name,
        level: facts.level,
        bit_depth: facts.bit_depth,
        chroma: facts.chroma,
        colour,
        hdr,
        hdr10_plus: frame.is_some_and(|f| {
            let record = [b"avcC", b"hvcC"].iter().find_map(|k| e.atom(k));
            hdr10_plus::in_frame(
                codec,
                f,
                hdr10_plus::units(codec, record.unwrap_or_default()),
            )
        }),
        dolby_vision: [b"dvcC", b"dvvC", b"dvwC"]
            .iter()
            .find_map(|k| e.atom(k))
            .and_then(|d| dolby_vision::parse_config(d).ok())
            .map(|c| DolbyVision {
                profile: c.profile,
                level: c.level,
                compatibility: c.bl_signal_compatibility_id,
            }),
        interlaced: facts.interlaced.or(e.atom(b"fiel").and_then(fiel)),
        parameter_sets_in_stream_only: facts.parameter_sets_in_stream_only,
        reorder_frames: facts.reorder_frames,
    }
}

/// The frame rate from the commonest sample duration, in the sample tables and any fragments,
/// and the media's time scale.
fn frame_rate(t: &Track, timing: &Timing) -> Option<(u64, u64)> {
    let duration = timing.commonest()?;
    (t.timescale > 0).then(|| snap(u64::from(t.timescale), u64::from(duration)))
}

mod atoms;
mod chapters;
#[cfg(test)]
mod tests;
mod timing;
