//! `--audio-codec flac` and `alac`: the audio beside copied video, decoded and encoded without
//! loss by `pieria transcode`'s encoder ([`crate::transcode::audio`]), on threads of their own.
//!
//! Its frames go into the copy as the copied ones do: placed among the video's by when they're
//! shown, in the segment of the last keyframe decoded at or before that. Frame k holds the
//! samples from 4,096 × k after the stream's first, whichever segment the copy starts at, so a
//! restarted copy's audio is the from-start copy's byte for byte.

use std::ffi::OsString;
use std::ops::ControlFlow;
use std::thread::Scope;

use pieria_compress as compress;
use pieria_core::Limits;
use pieria_downmix::Levels;
use pieria_fmp4::TrackSetup;
use pieria_probe::Report;
use pieria_remux::{Clock, File, Packet, Role, Segmenter, Start, Tracks, each_packet, rescale};

use super::Options;
use crate::convert::mixing;
use crate::transcode::audio::{self, AudioFrame, Become, Queue, Run, Wanted};
use crate::transcode::setup::{audio_stream, first_sample_ns};
use crate::{Failure, failure};

/// The flags that say what the audio becomes.
#[derive(Debug, Default)]
pub(super) struct Given {
    codec: Option<Become>,
    channels: Option<u8>,
    levels: Option<Levels>,
    compress: Option<compress::Settings>,
}

impl Given {
    /// Takes `flag` if it's one of these; `None` when it isn't, or its value isn't understood.
    pub(super) fn take(&mut self, flag: &str, value: &str) -> Option<()> {
        match flag {
            "--audio-codec" => {
                self.codec = Some(Become::named(value).filter(|&c| c != Become::Aac)?);
            }
            "--channels" => {
                self.channels = Some(value.parse().ok().filter(|c| [1, 2, 6].contains(c))?);
            }
            "--levels" => self.levels = Some(mixing::levels(value)?),
            "--compress" => self.compress = Some(compress::parse(value)?),
            _ => return None,
        }
        Some(())
    }

    /// What stream `audio` becomes beside a video stream if `video`; nothing where it's copied.
    /// `None` where the flags don't go together.
    pub(super) fn wanted(self, audio: Option<usize>, video: bool) -> Option<Option<Wanted>> {
        let codec = self.codec.unwrap_or(Become::Copy);
        if codec == Become::Copy {
            let changes =
                self.channels.is_some() || self.levels.is_some() || self.compress.is_some();
            return (!changes && (self.codec.is_none() || audio.is_some())).then_some(None);
        }
        let stream = audio.filter(|_| video)?;
        Some(Some(Wanted {
            stream,
            codec,
            channels: self.channels.unwrap_or(2),
            bit_rate: None,
            levels: self.levels,
            compress: self.compress,
        }))
    }
}

/// The converted audio under way.
pub(super) struct Converted {
    queue: Queue,
    track: TrackSetup,
    /// When the last frame handed over is shown, in the track's ticks.
    last: Option<i64>,
    ended: bool,
}

impl Converted {
    /// Starts converting what `wanted` names in the file `o` names, for a copy whose first
    /// video frame is decoded at `from_ns`, or from the file's start without it. Waits for the
    /// first block decoded, which says what the stream is.
    pub(super) fn start<'scope>(
        scope: &'scope Scope<'scope, '_>,
        (name, wanted): (&'scope OsString, &'scope Wanted),
        (source, file): (&std::fs::File, &File<'_>),
        report: &Report,
        from_ns: Option<i64>,
    ) -> Result<Self, Failure> {
        let zero_ns = first_sample_ns(source, file, audio_stream(report, wanted.stream)?)?;
        let run = Run::beside_copied(zero_ns, from_ns);
        let (mut queue, _) = audio::spawn(scope, name, wanted, (run, zero_ns))?;
        let track = queue.setup()?.mp4().cloned();
        let track = track.ok_or_else(|| Failure::new(4, "audio without a track to hold it"))?;
        Ok(Self {
            queue,
            track,
            last: None,
            ended: false,
        })
    }

    /// The track its frames go in.
    pub(super) fn track(&self) -> &TrackSetup {
        &self.track
    }

    /// The clock its frames' times come in.
    pub(super) fn clock(&self) -> Clock {
        Clock {
            timescale: self.track.timescale,
        }
    }

    /// Hands `segmenter` the frames that place a video frame decoded at `dts` on `video`'s
    /// clock, up to the first shown at or after it, or every frame left without one. Gives
    /// back the frames now placed.
    pub(super) fn feed(
        &mut self,
        segmenter: &mut Segmenter,
        until: Option<(i64, Clock)>,
    ) -> Result<Vec<(usize, Packet)>, Failure> {
        let mut placed = Vec::new();
        while !self.ended && !self.reached(until) {
            match self.queue.frame()? {
                Some(frame) => {
                    self.last = Some(frame.placed);
                    placed.extend(segmenter.push(packet(frame)));
                }
                None => {
                    self.ended = true;
                    placed.extend(segmenter.end_audio());
                }
            }
        }
        Ok(placed)
    }

    fn reached(&self, until: Option<(i64, Clock)>) -> bool {
        let (Some(last), Some((dts, video))) = (self.last, until) else {
            return false;
        };
        i128::from(last) * i128::from(video.timescale)
            >= i128::from(dts) * i128::from(self.track.timescale)
    }
}

fn packet(frame: AudioFrame) -> Packet {
    Packet {
        role: Role::Audio,
        pts: frame.samples,
        dts: frame.placed,
        duration: u64::try_from(frame.lasts).ok(),
        keyframe: true,
        data: frame.data,
    }
}

/// What the audio of `o` becomes, if it isn't copied: refused with status 4 where the copy is
/// `fmp4` or not and can't carry it.
pub(super) fn wanted(o: &Options, fmp4: bool) -> Result<Option<&Wanted>, Failure> {
    if o.convert.is_some() && !fmp4 {
        return Err(Failure::new(
            4,
            "MPEG-TS segments don't carry FLAC or ALAC (--format fmp4 does)",
        ));
    }
    Ok(o.convert.as_ref())
}

/// When the keyframe a copy from `start` begins with is decoded, in nanoseconds rounded down,
/// `clock` being the video's: the converted audio before it isn't needed.
pub(super) fn decoded_at(
    (source, file): (&std::fs::File, &File<'_>),
    tracks: &Tracks,
    start: Start,
    clock: Clock,
) -> Result<Option<i64>, Failure> {
    let mut dts = None;
    each_packet(source, file, tracks, Some(start), &Limits::default(), |p| {
        dts = Some(p.dts);
        Ok(ControlFlow::Break(()))
    })
    .map_err(failure)?;
    // A nanosecond early, whichever way it's rounded: the copy drops what comes before exactly.
    Ok(dts.map(|t| rescale(t, clock.timescale, 1_000_000_000).saturating_sub(1)))
}

#[cfg(test)]
mod tests;
