//! An MP4 track as a Matroska track: its codec's ID and private data, as Matroska's codec
//! mappings name them, and what the track says of its language, default flag, picture and sound.
//!
//! The codec private data is the codec's own record from the sample description: `avcC`,
//! `hvcC` and `av1C` as they are; AAC's AudioSpecificConfig from `esds`; Opus's `dOps` as the
//! `OpusHead` it holds the fields of (Encapsulation of Opus in ISO Base Media File Format,
//! 4.3.2, and RFC 7845, 5.1); FLAC's `dfLa` metadata blocks after `fLaC`, as a FLAC file starts
//! (Encapsulation of FLAC in ISO Base Media File Format, 3.3.2); ALAC's `alac` configuration
//! after its version and flags. A codec Matroska has no mapping for here is refused.

use pieria_core::Error;
use pieria_headers::{aac, esds, opus};
use pieria_mkv::{Audio, BlockAddition, Interlacing, Projection, Track, TrackKind, Video};
use pieria_mp4::{Entry, Orientation};
use pieria_probe::{Codec, Details, Stream};

use super::colour::colour;

/// Matroska's seek pre-roll for Opus, 80 ms, as its mapping recommends.
const OPUS_PRE_ROLL_NS: u64 = 80_000_000;

/// The Dolby Vision configuration atoms, kept as Matroska block addition mappings of the same
/// four-character type.
const DOLBY_VISION: [&[u8; 4]; 3] = [b"dvcC", b"dvvC", b"dvwC"];

/// What [`describe`] needs to know of an MP4 track beside its probe report.
pub(super) struct Source<'a> {
    pub track: &'a pieria_mp4::Track,
    pub stream: &'a Stream,
    /// How long its samples last: its tables', with its fragments' after them.
    pub times: &'a [pieria_mp4::TimeRun],
    /// How its display matrix turns its pictures, by quarters.
    pub shown: Option<Orientation>,
    /// The first bytes of its first sample, for MPEG audio's layer.
    pub first: &'a [u8],
    /// Where the media shown starts, in its ticks, by its edit list or gapless note.
    pub media_time: u64,
}

/// `s` as Matroska track `number`, with its codec delay where it has one: Opus's pre-skip, or for
/// other audio where its edit list starts its media, the media skipped, as ffmpeg writes it
/// (`docs/observations/mp4-to-matroska.md`).
pub(super) fn describe(s: &Source<'_>, number: u64) -> Result<Track, Error> {
    let entry = match s.track.entries.as_slice() {
        [one] => one,
        _ => {
            return Err(unsupported(
                "a track with other than one sample description",
            ));
        }
    };
    let (codec_id, codec_private) = codec(entry, &s.stream.codec, s.first)?;
    let kind = match &s.stream.details {
        Details::Video(_) => TrackKind::Video,
        Details::Audio(_) => TrackKind::Audio,
        _ => return Err(unsupported("a track that isn't video or audio, from MP4")),
    };
    let mut track = Track {
        number,
        uid: None,
        kind,
        codec_id: codec_id.to_owned(),
        codec_private,
        name: None,
        language: language(s.track),
        enabled: true,
        default: s.track.enabled,
        forced: false,
        hearing_impaired: None,
        visual_impaired: None,
        text_descriptions: None,
        original: None,
        commentary: None,
        default_duration_ns: None,
        codec_delay_ns: 0,
        seek_pre_roll_ns: 0,
        video: None,
        audio: None,
        compression: None,
        encrypted: false,
        chained_compression: false,
        max_block_addition_id: 0,
        block_additions: Vec::new(),
    };
    match &s.stream.details {
        Details::Video(v) => video(&mut track, s, entry, v)?,
        Details::Audio(a) => audio(&mut track, s, entry, a)?,
        _ => {}
    }
    Ok(track)
}

/// The Matroska codec ID and private data of a sample description.
fn codec(entry: &Entry, codec: &Codec, first: &[u8]) -> Result<(&'static str, Vec<u8>), Error> {
    let record = |kind: &[u8; 4], what| {
        entry
            .atom(kind)
            .map(<[u8]>::to_vec)
            .ok_or(unsupported(what))
    };
    Ok(match codec {
        Codec::H264 => (
            "V_MPEG4/ISO/AVC",
            record(b"avcC", "H.264 without its avcC")?,
        ),
        Codec::Hevc => (
            "V_MPEGH/ISO/HEVC",
            record(b"hvcC", "HEVC without its hvcC")?,
        ),
        Codec::Av1 => ("V_AV1", record(b"av1C", "AV1 without its av1C")?),
        Codec::Aac => ("A_AAC", aac_config(entry)?),
        Codec::Mp3 | Codec::Mp2 | Codec::Mp1 => (mpeg_audio(first)?, Vec::new()),
        Codec::Ac3 => ("A_AC3", Vec::new()),
        Codec::Eac3 => ("A_EAC3", Vec::new()),
        Codec::Dts => ("A_DTS", Vec::new()),
        Codec::TrueHd => ("A_TRUEHD", Vec::new()),
        Codec::Opus => ("A_OPUS", opus_head(entry)?),
        Codec::Flac => {
            let blocks = full_box(entry.atom(b"dfLa")).ok_or(unsupported("FLAC without dfLa"))?;
            ("A_FLAC", [b"fLaC".as_slice(), blocks].concat())
        }
        Codec::Alac => {
            let config = full_box(entry.atom(b"alac")).ok_or(unsupported("ALAC without alac"))?;
            ("A_ALAC", config.to_vec())
        }
        _ => return Err(unsupported("a codec not copied from MP4 into Matroska")),
    })
}

fn aac_config(entry: &Entry) -> Result<Vec<u8>, Error> {
    entry
        .atom(b"esds")
        .and_then(|d| esds::parse_esds(d).ok()?.decoder_specific_info)
        .ok_or(unsupported("AAC without its AudioSpecificConfig"))
}

/// MPEG audio's codec ID by the layer its first frame's header gives (ISO/IEC 11172-3's header:
/// twelve sync bits, the ID, then two bits of layer, 3 for Layer I and 1 for Layer III).
fn mpeg_audio(first: &[u8]) -> Result<&'static str, Error> {
    match first {
        [0xFF, b, ..] if b & 0xE0 == 0xE0 => match (b >> 1) & 3 {
            1 => Ok("A_MPEG/L3"),
            2 => Ok("A_MPEG/L2"),
            3 => Ok("A_MPEG/L1"),
            _ => Err(unsupported("MPEG audio of a reserved layer")),
        },
        _ => Err(unsupported("MPEG audio whose first frame has no header")),
    }
}

/// `dOps` as an `OpusHead`: the magic signature, version 1, then the same fields little-endian.
fn opus_head(entry: &Entry) -> Result<Vec<u8>, Error> {
    let dops = entry
        .atom(b"dOps")
        .ok_or(unsupported("Opus without dOps"))?;
    let c = opus::parse_dops(dops)?;
    let mut head = opus::MAGIC.to_vec();
    head.extend_from_slice(&[1, c.channels]);
    head.extend_from_slice(&c.pre_skip.to_le_bytes());
    head.extend_from_slice(&c.input_sample_rate.to_le_bytes());
    head.extend_from_slice(&c.output_gain.to_le_bytes());
    head.push(c.mapping_family);
    if let Some(m) = &c.mapping {
        head.extend_from_slice(&[m.streams, m.coupled]);
        head.extend_from_slice(&m.map);
    }
    Ok(head)
}

/// A full box's body after its version, which must be 0, and flags.
fn full_box(data: Option<&[u8]>) -> Option<&[u8]> {
    match data?.split_first_chunk::<4>()? {
        ([0, _, _, _], body) => Some(body),
        _ => None,
    }
}

fn video(
    track: &mut Track,
    s: &Source<'_>,
    entry: &Entry,
    v: &pieria_probe::Video,
) -> Result<(), Error> {
    // Shown at the stored width stretched by the pixels' aspect ratio, as ffmpeg sizes it.
    let (display_width, display_height) = match v.sample_aspect_ratio {
        Some((h, w)) if h != w && h > 0 && w > 0 => {
            let wide = u64::from(v.width) * u64::from(h);
            let width = (wide + u64::from(w) / 2) / u64::from(w);
            (Some(width), Some(u64::from(v.height)))
        }
        _ => (None, None),
    };
    track.default_duration_ns = average(s.times, s.track.timescale).or(v
        .frame_rate
        .filter(|&(n, d)| n > 0 && d > 0)
        .map(|(n, d)| ns_rounded(d, n)));
    track.video = Some(Video {
        pixel_width: u64::from(v.width),
        pixel_height: u64::from(v.height),
        display_width,
        display_height,
        display_unit: 0,
        interlacing: match v.interlaced {
            Some(true) => Interlacing::Interlaced,
            Some(false) => Interlacing::Progressive,
            None => Interlacing::Undetermined,
        },
        colour: colour(entry, v.colour.as_ref()),
        stereo_mode: 0,
        projection: s.shown.and_then(projection),
    });
    track.block_additions = dolby_vision(entry);
    Ok(())
}

/// How a track's pictures are turned, as a projection, in ffmpeg's terms
/// (`docs/observations/display-matrix.md`): its roll, after half a turn of yaw where they're
/// mirrored, which flips them left to right and not top to bottom. None where nothing is.
fn projection(shown: Orientation) -> Option<Projection> {
    let roll = match (shown.rotation, shown.mirrored) {
        (0, false) => return None,
        (rotation, false) => rotation,
        (rotation @ 1.., true) => rotation - 180,
        (rotation, true) => rotation + 180,
    };
    Some(Projection {
        kind: 0,
        private: Vec::new(),
        yaw: if shown.mirrored { 180.0 } else { 0.0 },
        pitch: 0.0,
        roll: f64::from(roll),
    })
}

/// The Dolby Vision configuration records of a sample description, as block addition mappings
/// whose type is the record's four-character code and whose extra data is the record, as
/// ffmpeg's copies carry them (`docs/observations/mp4-to-matroska.md`).
fn dolby_vision(entry: &Entry) -> Vec<BlockAddition> {
    DOLBY_VISION
        .iter()
        .filter_map(|kind| {
            entry.atom(kind).map(|data| BlockAddition {
                value: None,
                name: None,
                id_type: u64::from(u32::from_be_bytes(**kind)),
                extra_data: data.to_vec(),
            })
        })
        .collect()
}

fn audio(
    track: &mut Track,
    s: &Source<'_>,
    entry: &Entry,
    a: &pieria_probe::Audio,
) -> Result<(), Error> {
    let timescale = s.track.timescale;
    let (entry_rate, entry_channels) = match entry.kind {
        pieria_mp4::EntryKind::Audio {
            sample_rate,
            channels,
            ..
        } => (sample_rate, u32::from(channels)),
        _ => (0, 0),
    };
    let rate = a.sample_rate.unwrap_or(entry_rate);
    // AAC's own rate is the core's; SBR doubles what's heard (Matroska's
    // OutputSamplingFrequency).
    let core = (s.stream.codec == Codec::Aac)
        .then(|| aac::parse_audio_specific_config(&track.codec_private).ok())
        .flatten()
        .map(|c| c.sample_rate);
    let own = core.unwrap_or(rate);
    if own == 0 {
        return Err(unsupported("audio whose sample rate isn't known"));
    }
    track.audio = Some(Audio {
        sampling_frequency: f64::from(own),
        output_sampling_frequency: (rate != own && rate > 0).then_some(f64::from(rate)),
        channels: u64::from(a.channels.unwrap_or(entry_channels).max(1)),
        bit_depth: a.bit_depth.map(u64::from),
    });
    track.default_duration_ns =
        commonest(s.times).map(|ticks| ns_rounded(u64::from(ticks), u64::from(timescale)));
    if s.stream.codec == Codec::Opus {
        let pre_skip = opus::parse_dops(entry.atom(b"dOps").unwrap_or_default())?.pre_skip;
        track.codec_delay_ns = ns_rounded(u64::from(pre_skip), 48_000);
        track.seek_pre_roll_ns = OPUS_PRE_ROLL_NS;
    } else {
        track.codec_delay_ns = ns_rounded(s.media_time, u64::from(timescale));
    }
    Ok(())
}

/// A video frame's average duration in the track's time table, in nanoseconds: the frame rate
/// ffmpeg gives a copy (its average); None for a table with no time in it, as a fragmented
/// file's.
fn average(times: &[pieria_mp4::TimeRun], timescale: u32) -> Option<u64> {
    let frames: u64 = times.iter().map(|r| u64::from(r.count)).sum();
    let ticks: u128 = times
        .iter()
        .map(|r| u128::from(r.count) * u128::from(r.duration))
        .sum();
    let per = u128::from(timescale) * u128::from(frames);
    (ticks > 0 && per > 0)
        .then(|| u64::try_from((ticks * 1_000_000_000 + per / 2) / per).ok())
        .flatten()
}

/// The duration most samples last in a track's time table: an audio codec's frame, which an
/// encoder's priming and padding shorten at either end, and a muxer's rounding can change
/// here and there. None for a table with no time in it, as a fragmented file's.
pub(super) fn commonest(times: &[pieria_mp4::TimeRun]) -> Option<u32> {
    // Sorted rather than searched, so a table of many runs takes n log n steps, not n².
    let mut runs: Vec<(u32, u64)> = times
        .iter()
        .filter(|r| r.duration > 0)
        .map(|r| (r.duration, u64::from(r.count)))
        .collect();
    runs.sort_unstable_by_key(|&(d, _)| d);
    runs.chunk_by(|a, b| a.0 == b.0)
        .map(|same| {
            (
                same.iter().map(|&(_, n)| n).sum::<u64>(),
                same.first().map(|r| r.0),
            )
        })
        .max_by_key(|&(n, _)| n)
        .and_then(|(_, d)| d)
}

/// `ticks` of a clock of `per_second` ticks a second, in nanoseconds, to the nearest.
pub(super) fn ns_rounded(ticks: u64, per_second: u64) -> u64 {
    let ns = u128::from(ticks) * 1_000_000_000 + u128::from(per_second) / 2;
    u64::try_from(ns / u128::from(per_second.max(1))).unwrap_or(u64::MAX)
}

/// The track's language: its extended (BCP 47) tag, else its ISO 639-2 code in the bibliographic
/// form Matroska's older element holds, else `und`.
fn language(t: &pieria_mp4::Track) -> String {
    if let Some(tag) = t.language_tag.as_deref().filter(|s| !s.is_empty()) {
        return tag.to_owned();
    }
    let code = t.language.iso639().unwrap_or("und");
    bibliographic(code).unwrap_or(code).to_owned()
}

/// The twenty ISO 639-2 languages whose bibliographic code differs from the terminological one
/// MP4 stores, from the Library of Congress's code list: terminological, then bibliographic.
const BIBLIOGRAPHIC: [(&str, &str); 20] = [
    ("bod", "tib"),
    ("ces", "cze"),
    ("cym", "wel"),
    ("deu", "ger"),
    ("ell", "gre"),
    ("eus", "baq"),
    ("fas", "per"),
    ("fra", "fre"),
    ("hye", "arm"),
    ("isl", "ice"),
    ("kat", "geo"),
    ("mkd", "mac"),
    ("mri", "mao"),
    ("msa", "may"),
    ("mya", "bur"),
    ("nld", "dut"),
    ("ron", "rum"),
    ("slk", "slo"),
    ("sqi", "alb"),
    ("zho", "chi"),
];

fn bibliographic(code: &str) -> Option<&'static str> {
    BIBLIOGRAPHIC
        .iter()
        .find(|(t, _)| *t == code)
        .map(|(_, b)| *b)
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

#[cfg(test)]
mod tests;
