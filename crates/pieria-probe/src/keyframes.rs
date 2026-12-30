//! A video stream's keyframes, where copied video can be cut, with the times a host needs to
//! cut it: each keyframe's presentation time, its decode time where the container stores one,
//! and the stream's frame rate and reorder count to work decode times out where it doesn't.
//!
//! The times are on the file's own timeline, the same as [`Report::start_ns`]: Matroska's
//! block timestamps, MP4's sample times after the track's edit list, and a transport stream's
//! presentation times, counted on from the file's start across the 33-bit clock's wrap, as a
//! program stream's are, and on where its clock starts again.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_mp4::{FragmentSample, Movie, Track};
use pieria_ts::TransportStream;

use pieria_headers::{h264, hevc, mpeg2, vc1};

mod avc;
pub use avc::{avc_idrs, avc_mp4_track};

use crate::Codec;
use crate::report::{Container, Details, Report, SCHEMA};

/// A video stream's keyframes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct KeyframeList {
    /// [`SCHEMA`], the version of these types.
    pub schema: u32,
    /// The stream's place in the report's streams.
    pub stream: usize,
    /// The file's start time, as the report gives it.
    pub start_ns: Option<i64>,
    /// The stream's frame rate, as the report gives it.
    pub frame_rate: Option<(u64, u64)>,
    /// The frames the stream's decoder holds back, as the report gives it.
    pub reorder_frames: Option<u32>,
    /// The keyframes, in presentation order.
    pub keyframes: Vec<Keyframe>,
}

/// One keyframe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Keyframe {
    /// When it's shown, in nanoseconds on the file's timeline.
    pub pts_ns: i64,
    /// When it's decoded, where the container stores it: MP4, ASF, transport and program
    /// streams, not Matroska or AVI.
    pub dts_ns: Option<i64>,
}

/// The keyframes of the video stream at `stream` in the file's report, or of its first video
/// stream when `stream` is None. Matroska's come from its cues, or a walk of its clusters when it
/// has none for the stream; MP4's from its sync samples, fragments included; a transport
/// stream's from its random access points and a program stream's MPEG-2 video's from its
/// I-pictures, which take a walk of the whole file; AVI's from its
/// index, or its frames' data where the index doesn't say; ASF's from a walk of the whole file,
/// as its index doesn't name every one.
pub fn keyframes<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    stream: Option<usize>,
) -> Result<KeyframeList, Error> {
    let report = crate::probe(source, limits)?;
    let (index, s) = pick(&report, stream)?;
    let Details::Video(video) = &s.details else {
        return Err(not_video());
    };
    let mut keyframes = match report.container {
        Container::Matroska | Container::WebM => matroska(source, s.id, limits)?,
        Container::Mp4 | Container::QuickTime => mp4(source, s.id, limits)?,
        Container::MpegTs => ts(source, s.id, &s.codec, limits)?,
        Container::MpegPs => ps(source, s.id, &s.codec, limits)?,
        // Theora, Ogg's only video, isn't described as video.
        Container::Ogg => return Err(not_video()),
        Container::Avi => avi(source, s.id, limits)?,
        Container::Asf => asf(source, s.id, limits)?,
        // Files of one audio stream: never video.
        Container::Flac
        | Container::Wave
        | Container::Aiff
        | Container::WavPack
        | Container::Ape
        | Container::Musepack
        | Container::Mp3
        | Container::Adts
        | Container::Ac3
        | Container::Eac3
        | Container::Dts
        | Container::TrueHd => return Err(not_video()),
    };
    keyframes.sort_by_key(|k| k.pts_ns);
    keyframes.dedup();
    Ok(KeyframeList {
        schema: SCHEMA,
        stream: index,
        start_ns: report.start_ns,
        frame_rate: video.frame_rate,
        reorder_frames: video.reorder_frames,
        keyframes,
    })
}

/// An AVI stream's keyframes, shown as `pieria_avi::keyframes` works out: AVI stores no
/// presentation or decode times of its own beside the frame count, so no decode time is given.
fn avi<S: Source + ?Sized>(source: &S, id: u64, limits: &Limits) -> Result<Vec<Keyframe>, Error> {
    let file = pieria_avi::read(source, limits)?;
    let index = pieria_avi::read_index(source, &file, limits)?;
    let place = usize::try_from(id).unwrap_or(usize::MAX);
    let Some(s) = file.streams.get(place) else {
        return Err(not_video());
    };
    let (scale, rate) = (u128::from(s.scale), u128::from(s.rate.max(1)));
    Ok(pieria_avi::keyframes(source, &file, &index, place, limits)?
        .iter()
        .filter_map(|k| {
            let ns = u128::from(k.time) * scale * 1_000_000_000 / rate;
            Some(Keyframe {
                pts_ns: i64::try_from(ns).ok()?,
                dts_ns: None,
            })
        })
        .collect())
}

/// An ASF stream's keyframes, shown as `pieria_asf::keyframes` works out.
fn asf<S: Source + ?Sized>(source: &S, id: u64, limits: &Limits) -> Result<Vec<Keyframe>, Error> {
    let file = pieria_asf::read(source, limits)?;
    let place = file.streams.iter().position(|s| u64::from(s.number) == id);
    let place = place.ok_or(not_video())?;
    Ok(pieria_asf::keyframes(source, &file, place, limits)?
        .iter()
        .map(|k| Keyframe {
            pts_ns: k.time.saturating_mul(1_000_000),
            dts_ns: Some(k.decode.saturating_mul(1_000_000)),
        })
        .collect())
}

fn not_video() -> Error {
    Error::Unsupported {
        at: 0,
        what: "keyframes of a stream that isn't video",
    }
}

/// The stream asked for, or the first video stream.
pub(crate) fn pick(
    report: &Report,
    stream: Option<usize>,
) -> Result<(usize, &crate::Stream), Error> {
    match stream {
        Some(i) => report.streams.get(i).map(|s| (i, s)).ok_or(Error::Invalid {
            at: 0,
            what: "a stream number past the file's streams",
        }),
        None => report
            .streams
            .iter()
            .enumerate()
            .find(|(_, s)| matches!(s.details, Details::Video(_)))
            .ok_or(not_video()),
    }
}

fn matroska<S: Source + ?Sized>(
    source: &S,
    track: u64,
    limits: &Limits,
) -> Result<Vec<Keyframe>, Error> {
    let mkv = pieria_mkv::read(source, limits)?;
    let scale = i64::try_from(mkv.info.timestamp_scale).unwrap_or(i64::MAX);
    let cued: Vec<i64> = pieria_mkv::read_cues(source, &mkv, limits)?
        .iter()
        .filter(|c| c.track == track)
        .map(|c| i64::try_from(c.time).unwrap_or(i64::MAX))
        .collect();
    let times = if cued.is_empty() {
        pieria_mkv::keyframe_timestamps(source, &mkv, track, limits)?
    } else {
        cued
    };
    Ok(times
        .into_iter()
        .map(|t| Keyframe {
            pts_ns: t.saturating_mul(scale),
            dts_ns: None,
        })
        .collect())
}

fn mp4<S: Source + ?Sized>(source: &S, id: u64, limits: &Limits) -> Result<Vec<Keyframe>, Error> {
    let movie = pieria_mp4::read(source, limits)?;
    let track = movie
        .tracks
        .iter()
        .find(|t| u64::from(t.id) == id)
        .ok_or(Error::Invalid {
            at: 0,
            what: "a track the movie doesn't have",
        })?;
    let at = |ticks: i64| on_movie(&movie, track, ticks);
    // The tables of a file cut short list what it no longer holds.
    let held = held_by(source);
    let mut out: Vec<Keyframe> = pieria_mp4::keyframes(&track.sample_tables, limits)?
        .iter()
        .filter(|k| held(k.offset, k.size))
        .map(|k| Keyframe {
            pts_ns: at(k.presentation_time),
            dts_ns: Some(at(i64::try_from(k.decode_time).unwrap_or(i64::MAX))),
        })
        .collect();
    for f in whole_fragments(source, &movie, limits) {
        let f = f?;
        if u64::from(f.track) == id && f.sample.sync {
            limits.elements(
                u64::try_from(out.len())
                    .unwrap_or(u64::MAX)
                    .saturating_add(1),
                0,
            )?;
            out.push(Keyframe {
                pts_ns: at(f.sample.presentation_time),
                dts_ns: Some(at(i64::try_from(f.sample.decode_time).unwrap_or(i64::MAX))),
            });
        }
    }
    Ok(out)
}

/// The samples of `movie`'s fragments that `source` holds: in a file cut short, those before
/// the cut.
pub(crate) fn whole_fragments<'a, S: Source + ?Sized>(
    source: &'a S,
    movie: &'a Movie,
    limits: &'a Limits,
) -> impl Iterator<Item = Result<FragmentSample, Error>> + 'a {
    let held = held_by(source);
    pieria_mp4::fragments(source, movie, limits)
        .take_while(|f| match f {
            Ok(_) => true,
            Err(e) => movie.cut_short(source, &Err(e.clone()), limits).is_none(),
        })
        .filter(move |f| {
            f.as_ref()
                .map_or(true, |f| held(f.sample.offset, f.sample.size))
        })
}

/// Whether `source` holds a sample from its offset for its size.
pub(crate) fn held_by<S: Source + ?Sized>(source: &S) -> impl Fn(u64, u32) -> bool + use<S> {
    let size = source.size().unwrap_or(u64::MAX);
    move |offset, len| offset.saturating_add(u64::from(len)) <= size
}

/// A time in `track`'s media ticks on the movie's timeline in nanoseconds, through its edit
/// list as Apple's QuickTime File Format describes it: after the leading empty edits, counted
/// from the first edit's media time.
pub fn on_movie(movie: &Movie, track: &Track, ticks: i64) -> i64 {
    let empty: u64 = track
        .edits
        .iter()
        .take_while(|e| e.media_time.is_none())
        .map(|e| e.duration)
        .fold(0, u64::saturating_add);
    let media_time = track.edits.iter().find_map(|e| e.media_time).unwrap_or(0);
    let ns = |ticks: i128, scale: u32| {
        i64::try_from(ticks * 1_000_000_000 / i128::from(scale.max(1))).unwrap_or(i64::MAX)
    };
    ns(i128::from(empty), movie.timescale).saturating_add(ns(
        i128::from(ticks) - i128::from(media_time),
        track.timescale,
    ))
}

/// How many bytes of each PES packet's data are looked at for a keyframe: enough for the
/// delimiter, SEI messages and parameter sets before a picture's first slice.
pub(crate) const HEAD: usize = 4096;

/// A transport stream's keyframes: packets marked as random access points, and those whose
/// data the codec's own headers say start a keyframe, as Blu-ray's streams mark none.
fn ts<S: Source + ?Sized>(
    source: &S,
    pid: u64,
    codec: &Codec,
    limits: &Limits,
) -> Result<Vec<Keyframe>, Error> {
    let ts = pieria_ts::read(source, limits)?;
    let pid = u16::try_from(pid).map_err(|_| not_video())?;
    let start = start_ticks(&ts);
    let is_key = |data: &[u8]| match codec {
        Codec::H264 => h264::starts_keyframe(data),
        Codec::Hevc => hevc::starts_keyframe(data),
        Codec::Mpeg1Video | Codec::Mpeg2Video => mpeg2::starts_keyframe(data),
        Codec::Vc1 => vc1::starts_keyframe(data),
        _ => false,
    };
    Ok(
        pieria_ts::access_points_where(source, &ts, pid, HEAD, limits, is_key)?
            .iter()
            .filter_map(|p| {
                let pts = p.pts?;
                Some(Keyframe {
                    pts_ns: clock_ns(start, pts),
                    dts_ns: p.dts.map(|d| clock_ns(start, d)),
                })
            })
            .collect(),
    )
}

/// A program stream's keyframes: its MPEG-1 or MPEG-2 video's I-pictures, each at its packet's times or,
/// where its packet gives none, the time counted from the frames shown before it.
fn ps<S: Source + ?Sized>(
    source: &S,
    id: u64,
    codec: &Codec,
    limits: &Limits,
) -> Result<Vec<Keyframe>, Error> {
    if !matches!(codec, Codec::Mpeg1Video | Codec::Mpeg2Video) {
        return Err(Error::Unsupported {
            at: 0,
            what: "keyframes of video other than MPEG-1 and MPEG-2 in a program stream",
        });
    }
    let ps = pieria_ts::ps::read(source, limits)?;
    let id = u16::try_from(id).map_err(|_| not_video())?;
    let mut keyframes = Vec::new();
    pieria_ts::ps::each_picture_header(source, &ps, id, limits, |p| {
        if let (true, Some(pts)) = (p.keyframe, p.pts) {
            limits.elements(keyframes.len() as u64 + 1, p.offset)?;
            keyframes.push(Keyframe {
                pts_ns: crate::ps::ticks_ns(pts),
                dts_ns: p.dts.map(crate::ps::ticks_ns),
            });
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(keyframes)
}

/// The 33-bit presentation clock's ticks per second.
const CLOCK: i64 = 90_000;
const CLOCK_MASK: u64 = (1 << 33) - 1;

/// The file's earliest presentation time, in clock ticks.
pub(crate) fn start_ticks(ts: &TransportStream) -> u64 {
    ts.programs
        .iter()
        .flat_map(|p| &p.streams)
        .filter_map(|s| s.first_pts)
        .min()
        .unwrap_or(0)
}

/// A clock time in nanoseconds, counted on from `start` across the clock's wrap: within half
/// the clock's range before `start` it counts as before, as a decode time can be.
pub(crate) fn clock_ns(start: u64, ticks: u64) -> i64 {
    let ahead = ticks.wrapping_sub(start) & CLOCK_MASK;
    let offset =
        i64::try_from(ahead).unwrap_or(0) - if ahead > CLOCK_MASK / 2 { 1 << 33 } else { 0 };
    let start = i64::try_from(start).unwrap_or(0);
    i64::try_from((i128::from(start) + i128::from(offset)) * 1_000_000_000 / i128::from(CLOCK))
        .unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests;
