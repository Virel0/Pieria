//! The frames of an MP4 file's tracks, and where a copy from a later keyframe reads each from.

use std::collections::VecDeque;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_mp4::Movie;

use super::{Packet, Role, Start, Wanted, edit_shift, mp4_track};
use crate::budget::Budget;
use crate::sample_times::Counted;

/// Calls `each` with the frames of `tracks`, as [`each_packet`](super::each_packet) does.
pub(super) fn each<S: Source + ?Sized>(
    source: &S,
    movie: &Movie,
    tracks: Wanted,
    start: Option<Start>,
    limits: &Limits,
    mut counted: Option<&mut Counted>,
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
    let shift = |n: u32| mp4_track(movie, u64::from(n)).and_then(|t| edit_shift(movie, t));
    let shifts = (
        video.map(shift).transpose()?.unwrap_or(0),
        audio.map(shift).transpose()?.unwrap_or(0),
    );
    let from = start.map_or(0, |s| s.at);
    let sound = match (video, audio, start) {
        (Some(v), Some(a), Some(s)) => audio_from(source, movie, v, a, s, limits)?,
        _ => from,
    };
    let video_from = video.map(|v| (v, from));
    let from: Vec<(u32, u64)> = video_from
        .into_iter()
        .chain(audio.map(|a| (a, sound)))
        .collect();
    // What's read from the file is counted, so an index can't copy its bytes many times over.
    let mut budget = Budget::of(source);
    pieria_mp4::each_sample_from(source, movie, &from, limits, |s| {
        budget.take(u64::from(s.sample.size), s.sample.offset)?;
        let (role, shift) = if Some(s.track) == video {
            (Role::Video, shifts.0)
        } else {
            (Role::Audio, shifts.1)
        };
        let dts = i64::try_from(s.sample.decode_time).unwrap_or(i64::MAX);
        let mut packet = Packet {
            role,
            pts: s.sample.presentation_time.saturating_add(shift),
            dts: dts.saturating_add(shift),
            duration: Some(u64::from(s.duration)),
            keyframe: s.sample.sync,
            data: s.data,
        };
        if let (Role::Audio, Some(c)) = (role, counted.as_deref_mut()) {
            c.count(&mut packet);
        }
        each(packet)
    })
}

/// The first sample of the track `audio` decoded at or after the keyframe `start` of the track
/// `video`, which a file may store before the keyframe: a muxer that writes each track's samples
/// a chunk at a time can put the audio's chunk first. Never after the keyframe's own offset, and
/// that offset where no audio follows the keyframe. A fragmented file's fragments are walked up
/// to the keyframe's.
fn audio_from<S: Source + ?Sized>(
    source: &S,
    movie: &Movie,
    video: u32,
    audio: u32,
    start: Start,
    limits: &Limits,
) -> Result<u64, Error> {
    let (v, a) = (
        mp4_track(movie, u64::from(video))?,
        mp4_track(movie, u64::from(audio))?,
    );
    let (v_shift, a_shift) = (edit_shift(movie, v)?, edit_shift(movie, a)?);
    let is_keyframe = |s: &pieria_mp4::Sample| {
        s.sync && s.presentation_time.checked_add(v_shift) == Some(start.keyframe_pts)
    };
    let due = |sound: u64, picture: u64| {
        (i128::from(sound) + i128::from(a_shift)) * i128::from(v.timescale)
            >= (i128::from(picture) + i128::from(v_shift)) * i128::from(a.timescale)
    };
    let mut keyframe = None;
    for sample in pieria_mp4::samples(&v.sample_tables)? {
        let sample = sample?;
        if is_keyframe(&sample) {
            keyframe = Some(sample.decode_time);
            break;
        }
    }
    if let Some(at) = keyframe {
        for sample in pieria_mp4::samples(&a.sample_tables)? {
            let sample = sample?;
            if due(sample.decode_time, at) {
                return Ok(start.at.min(sample.offset));
            }
        }
    }
    // Audio met before the keyframe, less what's decoded before the pictures met since.
    let mut waiting = VecDeque::new();
    for f in pieria_mp4::fragments(source, movie, limits).only(&[video, audio]) {
        let f = f?;
        let (time, offset) = (f.sample.decode_time, f.sample.offset);
        match keyframe {
            None if f.track == audio => waiting.push_back((time, offset)),
            None => {
                while waiting.front().is_some_and(|&(t, _)| !due(t, time)) {
                    waiting.pop_front();
                }
                if is_keyframe(&f.sample) {
                    keyframe = Some(time);
                    if let Some(&(_, offset)) = waiting.front() {
                        return Ok(start.at.min(offset));
                    }
                }
            }
            Some(at) if f.track == audio && due(time, at) => return Ok(start.at.min(offset)),
            Some(_) if f.track == video && offset > start.at => break,
            Some(_) => {}
        }
    }
    Ok(start.at)
}
