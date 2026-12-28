//! The frames of a remux's video and audio tracks, from a Matroska, MP4 or AVI file, on the
//! file's timeline in each track's own ticks, with a decode time for every frame.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_mkv::Matroska;
use pieria_mp4::{Movie, Track};

use crate::DecodeTimes;
use crate::sample_times::{Counted, counted_clock};

pub(crate) mod avi;
mod cut;
mod laces;
pub(crate) mod mp4;
pub(crate) mod program;
pub(crate) mod transport;

pub use cut::{cut_short, ends_early, whole};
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
    /// When it's decoded, likewise: as stored, or worked out for Matroska's video. Audio
    /// counted in samples ([`Tracks::audio_samples`]) keeps its stored time here, which places
    /// it among the segments; its counted time is the presentation time.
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
    /// The audio's sample rate and the samples each of its frames holds, where its codec's
    /// frames all hold the same ([`audio_samples`](crate::audio_samples)). Its times are then
    /// counted in samples, as ffmpeg's copies count them (`docs/observations/ts-audio-only.md`),
    /// from the first audio frame read, on a clock holding both its stored ticks and its
    /// samples. None keeps the stored times. ffmpeg counts Matroska's audio this way into
    /// MPEG-TS and fMP4 alike, and MP4's into MPEG-TS only: its fMP4 copies of MP4 keep the
    /// stored times.
    pub audio_samples: Option<(u32, i64)>,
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
    /// An AVI file and its index. Its streams' IDs are their places in the file.
    Avi(&'a pieria_avi::Avi, &'a pieria_avi::Index),
    /// A transport stream, whose streams' IDs are their packet IDs. [`each_packet`] reads its video
    /// to be decoded; to be copied, it's read by
    /// [`each_transport_packet`](crate::each_transport_packet).
    Ts(&'a pieria_ts::TransportStream),
    /// A program stream, whose streams' IDs are their numbers. Its MPEG-2 video is read to be
    /// decoded; nothing is copied from it.
    Ps(&'a pieria_ts::ps::ProgramStream),
}

/// Each track's clock: the video's, then the audio's, which for audio counted in samples
/// ([`Tracks::audio_samples`]) holds both its stored ticks and its samples.
pub fn clocks(file: &File<'_>, tracks: &Tracks) -> Result<(Clock, Option<Clock>), Error> {
    let video = match file {
        File::Matroska(mkv) => matroska_clock(mkv)?,
        File::Mp4(movie) => Clock {
            timescale: mp4_track(movie, tracks.video)?.timescale,
        },
        File::Avi(a, _) => avi::clock(a, tracks.video)?,
        File::Ts(_) | File::Ps(_) => Clock {
            timescale: transport::CLOCK,
        },
    };
    let audio = tracks
        .audio
        .map(|id| audio_clock(file, id))
        .transpose()?
        .map(|stored| Clock {
            timescale: counted_clock(stored.timescale, counted_samples(file, tracks))
                .unwrap_or(stored.timescale),
        });
    Ok((video, audio))
}

/// The clock of the audio track `audio` (Matroska's track number, MP4's track ID).
pub fn audio_clock(file: &File<'_>, audio: u64) -> Result<Clock, Error> {
    match file {
        File::Matroska(mkv) => matroska_clock(mkv),
        File::Mp4(movie) => mp4_track(movie, audio).map(|t| Clock {
            timescale: t.timescale,
        }),
        File::Avi(a, _) => avi::clock(a, audio),
        File::Ts(_) | File::Ps(_) => Ok(Clock {
            timescale: transport::CLOCK,
        }),
    }
}

/// Locate an indexed keyframe by presentation time in video ticks on the file's timeline.
/// Reading starts at its Matroska cluster, MP4 sample or AVI chunk data.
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
            let cues = pieria_mkv::read_cues(source, mkv, limits)?;
            let mut cues = cues.iter().filter(|c| c.track == video).peekable();
            // A file cut short has lost its cues, which come last.
            if cues.peek().is_none() {
                pieria_mkv::keyframes_cluster(source, mkv, video, stored, limits)?
            } else {
                cues.find(|c| i64::try_from(c.time).ok() == Some(stored))
                    .map(|c| c.cluster_at)
            }
        }
        File::Avi(a, index) => {
            return avi::start_at(source, a, index, video, keyframe_pts, limits);
        }
        File::Ts(ts) => {
            return transport::transport_start(source, ts, video, keyframe_pts, limits)?
                .filter(|s| s.keyframe_pts == keyframe_pts)
                .ok_or(unlisted);
        }
        File::Ps(ps) => {
            return program::program_start(source, ps, video, keyframe_pts, limits)?
                .filter(|s| s.keyframe_pts == keyframe_pts)
                .ok_or(unlisted);
        }
        File::Mp4(movie) => {
            let track = mp4_track(movie, video)?;
            let shift = edit_shift(movie, track)?;
            let matches = |pts: i64| pts.checked_add(shift) == Some(keyframe_pts);
            let mut offset = pieria_mp4::keyframes(&track.sample_tables, limits)?
                .iter()
                .find(|k| matches(k.presentation_time))
                .map(|k| k.offset);
            // Fragment sync samples can follow a nonempty movie index. Walk only
            // the chosen track's metadata and stop at the matching keyframe.
            if movie.fragmented && offset.is_none() {
                for sample in pieria_mp4::fragments(source, movie, limits).only(&[track.id]) {
                    let sample = sample?.sample;
                    if sample.sync && matches(sample.presentation_time) {
                        offset = Some(sample.offset);
                        break;
                    }
                }
            }
            offset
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
    let mut counted = counting(file, tracks)?;
    match file {
        File::Matroska(mkv) => {
            let counted = counted.as_mut();
            matroska(source, mkv, wanted, start, limits, counted, &mut each)
        }
        File::Mp4(movie) => {
            let timing = mp4::Timing {
                counted: counted.as_mut(),
                from: None,
            };
            mp4::each(source, movie, wanted, start, limits, timing, &mut each)
        }
        // AVI's audio is stored a frame or a set number of samples a chunk: its times count
        // samples already.
        File::Avi(a, index) => avi::each(source, a, index, wanted, start, limits, &mut each),
        File::Ts(ts) => transport::each(source, ts, wanted, start, limits, &mut each),
        File::Ps(ps) => program::each(source, ps, wanted, start, limits, &mut each),
    }
}

/// What counts a copy's audio times in samples, where [`Tracks::audio_samples`] asks, on the
/// clock [`clocks`] gives.
fn counting(file: &File<'_>, tracks: &Tracks) -> Result<Option<Counted>, Error> {
    let (Some(id), Some(samples)) = (tracks.audio, counted_samples(file, tracks)) else {
        return Ok(None);
    };
    Ok(Counted::new(audio_clock(file, id)?.timescale, samples))
}

/// [`Tracks::audio_samples`], but for AVI, whose audio times count samples as stored.
fn counted_samples(file: &File<'_>, tracks: &Tracks) -> Option<(u32, i64)> {
    tracks
        .audio_samples
        .filter(|_| !matches!(file, File::Avi(..)))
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
        File::Matroska(mkv) => matroska(source, mkv, wanted, None, limits, None, &mut each),
        File::Mp4(movie) => mp4::each(
            source,
            movie,
            wanted,
            None,
            limits,
            mp4::Timing::default(),
            &mut each,
        ),
        File::Avi(a, index) => avi::each(source, a, index, wanted, None, limits, &mut each),
        File::Ts(ts) => transport::each(source, ts, wanted, None, limits, &mut each),
        File::Ps(ps) => program::each(source, ps, wanted, None, limits, &mut each),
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
    mut counted: Option<&mut Counted>,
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
    let video_duration = tracks.video.and_then(default_ns).map(|ns| ns / scale);
    // Frames laced into one block share its time; each is placed through the block's
    // duration by where it sits in the lace, as ffmpeg places them.
    let laces = Laces::new(tracks.audio.and_then(default_ns), scale);
    let delays = (
        codec_delay(mkv, tracks.video),
        codec_delay(mkv, tracks.audio),
    );
    let (rate_num, rate_den) = tracks.frame_rate;
    // A frame lasts den/num seconds: den * timescale / num ticks.
    let decode_times = if start.is_some() {
        DecodeTimes::new
    } else {
        DecodeTimes::at_file_start
    };
    let mut decode = decode_times(
        tracks.reorder_frames,
        rate_den.saturating_mul(u64::from(clock.timescale)),
        rate_num,
    );
    let numbers: Vec<u64> = tracks.video.into_iter().chain(tracks.audio).collect();
    let mut stopped = false;
    let mut skip_until = start.map(|s| s.keyframe_pts);
    let ended = pieria_mkv::each_frame(source, mkv, &numbers, start.map(|s| s.at), limits, |f| {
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
                duration: video_duration,
                keyframe: f.keyframe,
                data: Vec::new(),
            };
            let mut ready = decode.push(timestamp, (packet(0), f.data));
            send_ready(&mut ready, each)?
        } else {
            let (at, duration) = laces.place(f.lace, f.duration)?;
            let pts = timestamp.saturating_add(i64::try_from(at).unwrap_or(i64::MAX));
            let mut packet = Packet {
                role: Role::Audio,
                pts,
                dts: pts,
                duration,
                keyframe: f.keyframe,
                data: f.data,
            };
            // ffmpeg's copy from a later keyframe reads from the keyframe on and counts from
            // the first audio frame after it. Audio stored before the keyframe in its cluster,
            // which that copy skips, keeps its stored times here.
            match counted.as_deref_mut() {
                Some(c) if skip_until.is_some() => c.keep(&mut packet),
                Some(c) => c.count(&mut packet),
                None => {}
            }
            each(packet)?
        };
        stopped = flow.is_break();
        Ok(flow)
    });
    if stopped {
        return Ok(());
    }
    // A file cut short still gives the frames held back, and then says it was cut.
    if mkv.cut_short(source, &ended).is_none() {
        ended.clone()?;
    }
    let mut ready = decode.finish();
    if send_ready(&mut ready, each)?.is_break() {
        return Ok(());
    }
    ended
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

/// Whether every sample of MP4 track `id` lasts the same in its tables (`stts`); false in
/// Matroska, which stores no such table.
pub(crate) fn samples_last_alike(file: &File<'_>, id: u64) -> bool {
    match file {
        File::Matroska(_) | File::Avi(..) | File::Ts(_) | File::Ps(_) => false,
        File::Mp4(movie) => mp4_track(movie, id).is_ok_and(|t| {
            t.sample_tables
                .times
                .windows(2)
                .all(|w| matches!(w, [a, b] if a.duration == b.duration))
        }),
    }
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
/// QuickTime File Format describes the edit list. An edit list moving them further than a
/// timestamp holds is refused rather than taken as no move.
pub fn edit_shift(movie: &Movie, track: &Track) -> Result<i64, Error> {
    let empty: u64 = track
        .edits
        .iter()
        .take_while(|e| e.media_time.is_none())
        .map(|e| e.duration)
        .fold(0, u64::saturating_add);
    let media_time = track.edits.iter().find_map(|e| e.media_time).unwrap_or(0);
    let empty_ticks =
        i128::from(empty) * i128::from(track.timescale) / i128::from(movie.timescale.max(1));
    i64::try_from(empty_ticks - i128::from(media_time)).map_err(|_| Error::Invalid {
        at: 0,
        what: "an edit list moving times further than a timestamp holds",
    })
}
