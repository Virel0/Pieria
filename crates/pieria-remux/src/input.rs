//! The frames of a remux's video and audio tracks, from a Matroska or MP4 file, on the file's
//! timeline in each track's own ticks, with a decode time for every frame.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_mkv::Matroska;
use pieria_mp4::{Movie, Track};

use crate::DecodeTimes;

mod laces;

use laces::Laces;

/// Which of the remux's tracks a frame belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The video track.
    Video,
    /// The audio track.
    Audio,
}

/// One frame to copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    /// Its track.
    pub role: Role,
    /// When it's shown, in its track's ticks on the file's timeline.
    pub pts: i64,
    /// When it's decoded, likewise: as stored, or worked out for Matroska's video.
    pub dts: i64,
    /// How long it lasts in ticks, where the file says.
    pub duration: Option<u64>,
    /// Whether playback can start at it.
    pub keyframe: bool,
    /// Its bytes, as stored.
    pub data: Vec<u8>,
}

/// A track's ticks per second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// Ticks per second.
    pub timescale: u32,
}

/// The tracks to copy, by their IDs in the file (Matroska's track numbers, MP4's track IDs),
/// and what's needed to work out the video's decode times where the file stores none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tracks {
    /// The video track.
    pub video: u64,
    /// The audio track, if any.
    pub audio: Option<u64>,
    /// Frames the video's decoder holds back.
    pub reorder_frames: u32,
    /// The video's frame rate, as a fraction.
    pub frame_rate: (u64, u64),
}

/// The tracks a reading takes: [`Tracks`], or an audio track alone.
#[derive(Debug, Clone, Copy)]
struct Wanted {
    video: Option<u64>,
    audio: Option<u64>,
    reorder_frames: u32,
    frame_rate: (u64, u64),
}

impl From<&Tracks> for Wanted {
    fn from(t: &Tracks) -> Self {
        Self {
            video: Some(t.video),
            audio: t.audio,
            reorder_frames: t.reorder_frames,
            frame_rate: t.frame_rate,
        }
    }
}

/// Where a copy that doesn't start with the file starts: a keyframe of the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Start {
    /// Where reading starts: for Matroska, the position of the cluster holding the keyframe
    /// (as its cue point gives it); for MP4, the keyframe sample's offset.
    pub at: u64,
    /// The keyframe's presentation time, in the video's ticks. Video frames before it are
    /// skipped, so Matroska's decode times are worked out from it on, as a copy that seeks to
    /// it does.
    pub keyframe_pts: i64,
}

/// The file the frames come from, read.
pub enum File<'a> {
    /// A Matroska or WebM file.
    Matroska(&'a Matroska),
    /// An MP4 or QuickTime file.
    Mp4(&'a Movie),
}

/// Each track's clock: the video's, then the audio's.
pub fn clocks(file: &File<'_>, tracks: &Tracks) -> Result<(Clock, Option<Clock>), Error> {
    match file {
        File::Matroska(mkv) => {
            let clock = matroska_clock(mkv)?;
            Ok((clock, tracks.audio.map(|_| clock)))
        }
        File::Mp4(movie) => {
            let clock = |id: u64| {
                mp4_track(movie, id).map(|t| Clock {
                    timescale: t.timescale,
                })
            };
            Ok((clock(tracks.video)?, tracks.audio.map(clock).transpose()?))
        }
    }
}

/// The clock of the audio track `audio` (Matroska's track number, MP4's track ID).
pub fn audio_clock(file: &File<'_>, audio: u64) -> Result<Clock, Error> {
    match file {
        File::Matroska(mkv) => matroska_clock(mkv),
        File::Mp4(movie) => mp4_track(movie, audio).map(|t| Clock {
            timescale: t.timescale,
        }),
    }
}

/// Where a copy starting at the video keyframe shown at `keyframe_pts` (in the video's ticks,
/// on the file's timeline) starts reading: the cluster its cue point names in Matroska, its
/// sample's offset in MP4. A keyframe the index doesn't list is refused.
pub fn start_at<S: Source + ?Sized>(
    source: &S,
    file: &File<'_>,
    video: u64,
    keyframe_pts: i64,
    limits: &Limits,
) -> Result<Start, Error> {
    let unlisted = Error::Invalid {
        at: 0,
        what: "a start time that isn't a keyframe in the file's index",
    };
    let at = match file {
        File::Matroska(mkv) => {
            let stored = keyframe_pts.saturating_add(codec_delay(mkv, Some(video)));
            pieria_mkv::read_cues(source, mkv, limits)?
                .iter()
                .find(|c| c.track == video && i64::try_from(c.time).ok() == Some(stored))
                .map(|c| c.cluster_at)
        }
        File::Mp4(movie) => {
            let track = mp4_track(movie, video)?;
            let shift = edit_shift(movie, track);
            pieria_mp4::keyframes(&track.sample_tables, limits)?
                .iter()
                .find(|k| k.presentation_time.saturating_add(shift) == keyframe_pts)
                .map(|k| k.offset)
        }
    };
    Ok(Start {
        at: at.ok_or(unlisted)?,
        keyframe_pts,
    })
}

/// Calls `each` with every frame of `tracks`, from the file's start or from `start`, until the
/// file ends or `each` says to stop. Video frames come with their decode times; for Matroska, a few frames late, as
/// working them out needs the frames held back.
pub fn each_packet<S: Source + ?Sized>(
    source: &S,
    file: &File<'_>,
    tracks: &Tracks,
    start: Option<Start>,
    limits: &Limits,
    mut each: impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let wanted = Wanted::from(tracks);
    match file {
        File::Matroska(mkv) => matroska(source, mkv, wanted, start, limits, &mut each),
        File::Mp4(movie) => {
            let from = start.map(|s| s.at);
            mp4(source, movie, wanted, from, limits, &mut each)
        }
    }
}

/// Calls `each` with every frame of the audio track `audio`, from the file's start, until the
/// file ends or `each` says to stop: an audio-only copy's frames, as [`each_packet`] gives a
/// copy's audio.
pub fn each_audio_packet<S: Source + ?Sized>(
    source: &S,
    file: &File<'_>,
    audio: u64,
    limits: &Limits,
    mut each: impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let wanted = Wanted {
        video: None,
        audio: Some(audio),
        reorder_frames: 0,
        frame_rate: (1, 1),
    };
    match file {
        File::Matroska(mkv) => matroska(source, mkv, wanted, None, limits, &mut each),
        File::Mp4(movie) => mp4(source, movie, wanted, None, limits, &mut each),
    }
}

/// Track `number`'s codec delay in the file's ticks. Frames are shown that much earlier than
/// their blocks say, as ffmpeg gives them: an AAC encoder's priming samples come before 0. The
/// delay is rounded to the nearest tick: AC-3's 256 samples at 44.1 kHz, 5.8 ms, put its first
/// frame at -6 ms. A copy from a later keyframe looks its cue up by the same rounding.
fn codec_delay(mkv: &Matroska, number: Option<u64>) -> i64 {
    let ns = number
        .and_then(|n| mkv.tracks.iter().find(|t| t.number == n))
        .map_or(0, |t| t.codec_delay_ns);
    let scale = mkv.info.timestamp_scale.max(1);
    i64::try_from(ns.saturating_add(scale / 2) / scale).unwrap_or(0)
}

fn matroska_clock(mkv: &Matroska) -> Result<Clock, Error> {
    let scale = mkv.info.timestamp_scale.max(1);
    match u32::try_from(1_000_000_000 / scale) {
        Ok(timescale) if 1_000_000_000 % scale == 0 => Ok(Clock { timescale }),
        _ => Err(Error::Unsupported {
            at: 0,
            what: "a timestamp scale that isn't a whole fraction of a second",
        }),
    }
}

fn matroska<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    tracks: Wanted,
    start: Option<Start>,
    limits: &Limits,
    each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let clock = matroska_clock(mkv)?;
    let default_ns = |number: u64| {
        mkv.tracks
            .iter()
            .find(|t| t.number == number)
            .and_then(|t| t.default_duration_ns)
    };
    let scale = mkv.info.timestamp_scale.max(1);
    let durations = (
        tracks.video.and_then(default_ns).map(|ns| ns / scale),
        tracks.audio.and_then(default_ns).map(|ns| ns / scale),
    );
    // Frames laced into one block share its time. An audio-only copy places them through the
    // block's duration, as ffmpeg does, holding each block until the next frame shows it's
    // whole. A copy with video hands each frame on as it's read, a DefaultDuration after the
    // one before: holding blocks back cost the copy with video more than it can spare on the
    // static build (`docs/benchmarks/2026-12-07-remux-audio.md`).
    let mut laces = tracks
        .video
        .is_none()
        .then(|| Laces::new(tracks.audio.and_then(default_ns), scale));
    let mut last_audio: Option<(i64, i64)> = None;
    let delays = (
        codec_delay(mkv, tracks.video),
        codec_delay(mkv, tracks.audio),
    );
    let (rate_num, rate_den) = tracks.frame_rate;
    // A frame lasts den/num seconds: den * timescale / num ticks.
    let mut decode = DecodeTimes::new(
        tracks.reorder_frames,
        rate_den.saturating_mul(u64::from(clock.timescale)),
        rate_num,
    );
    let numbers: Vec<u64> = tracks.video.into_iter().chain(tracks.audio).collect();
    let mut stopped = false;
    let mut skip_until = start.map(|s| s.keyframe_pts);
    pieria_mkv::each_frame(source, mkv, &numbers, start.map(|s| s.at), limits, |f| {
        let video = Some(f.track) == tracks.video;
        let delay = if video { delays.0 } else { delays.1 };
        let timestamp = f.timestamp.saturating_sub(delay);
        if video && skip_until.is_some() {
            if f.keyframe && skip_until == Some(timestamp) {
                skip_until = None;
            } else {
                return Ok(ControlFlow::Continue(()));
            }
        }
        let flow = if video {
            let packet = |dts| Packet {
                role: Role::Video,
                pts: timestamp,
                dts,
                duration: durations.0,
                keyframe: f.keyframe,
                data: Vec::new(),
            };
            let mut ready = decode.push(timestamp, (packet(0), f.data));
            send_ready(&mut ready, each)?
        } else if let Some(laces) = laces.as_mut() {
            laces.push((timestamp, f.duration, f.keyframe), f.data, each)?
        } else {
            let pts = match last_audio {
                Some((block, previous)) if block == timestamp => {
                    let step = durations.1.ok_or(Error::Unsupported {
                        at: 0,
                        what: "laced audio frames without a default duration",
                    })?;
                    previous.saturating_add(i64::try_from(step).unwrap_or(i64::MAX))
                }
                _ => timestamp,
            };
            last_audio = Some((timestamp, pts));
            each(Packet {
                role: Role::Audio,
                pts,
                dts: pts,
                duration: durations.1,
                keyframe: f.keyframe,
                data: f.data,
            })?
        };
        stopped = flow.is_break();
        Ok(flow)
    })?;
    if stopped {
        return Ok(());
    }
    let held = laces.as_mut().map(|l| l.finish(each)).transpose()?;
    if held.is_some_and(|flow| flow.is_break()) {
        return Ok(());
    }
    let mut ready = decode.finish();
    send_ready(&mut ready, each).map(drop)
}

/// Hands on video frames whose decode times are known.
fn send_ready(
    ready: &mut Vec<(i64, (Packet, Vec<u8>))>,
    each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<ControlFlow<()>, Error> {
    for (dts, (mut packet, data)) in ready.drain(..) {
        packet.dts = dts;
        packet.data = data;
        if each(packet)?.is_break() {
            return Ok(ControlFlow::Break(()));
        }
    }
    Ok(ControlFlow::Continue(()))
}

fn mp4_track(movie: &Movie, id: u64) -> Result<&Track, Error> {
    movie
        .tracks
        .iter()
        .find(|t| u64::from(t.id) == id)
        .ok_or(Error::Invalid {
            at: 0,
            what: "a track the movie doesn't have",
        })
}

/// How far a track's media times move to land on the movie's timeline, in the track's ticks:
/// past the leading empty edits, counted from the first edit's media time, as Apple's
/// QuickTime File Format describes the edit list.
fn edit_shift(movie: &Movie, track: &Track) -> i64 {
    let empty: u64 = track
        .edits
        .iter()
        .take_while(|e| e.media_time.is_none())
        .map(|e| e.duration)
        .fold(0, u64::saturating_add);
    let media_time = track.edits.iter().find_map(|e| e.media_time).unwrap_or(0);
    let empty_ticks =
        i128::from(empty) * i128::from(track.timescale) / i128::from(movie.timescale.max(1));
    i64::try_from(empty_ticks - i128::from(media_time)).unwrap_or(0)
}

fn mp4<S: Source + ?Sized>(
    source: &S,
    movie: &Movie,
    tracks: Wanted,
    from: Option<u64>,
    limits: &Limits,
    each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let id = |n: u64| {
        u32::try_from(n).map_err(|_| Error::Invalid {
            at: 0,
            what: "a track ID out of range",
        })
    };
    let video = tracks.video.map(id).transpose()?;
    let audio = tracks.audio.map(id).transpose()?;
    let shift = |n: u32| mp4_track(movie, u64::from(n)).map(|t| edit_shift(movie, t));
    let shifts = (
        video.map(shift).transpose()?.unwrap_or(0),
        audio.map(shift).transpose()?.unwrap_or(0),
    );
    let ids: Vec<u32> = video.into_iter().chain(audio).collect();
    pieria_mp4::each_sample(source, movie, &ids, from, limits, |s| {
        let (role, shift) = if Some(s.track) == video {
            (Role::Video, shifts.0)
        } else {
            (Role::Audio, shifts.1)
        };
        let dts = i64::try_from(s.sample.decode_time).unwrap_or(i64::MAX);
        each(Packet {
            role,
            pts: s.sample.presentation_time.saturating_add(shift),
            dts: dts.saturating_add(shift),
            duration: Some(u64::from(s.duration)),
            keyframe: s.sample.sync,
            data: s.data,
        })
    })
}
