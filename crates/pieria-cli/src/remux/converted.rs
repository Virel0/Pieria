//! `--audio-codec aac`, `flac` and `alac`: the audio beside copied video, decoded and encoded by
//! `pieria transcode`'s encoders ([`crate::transcode::audio`]), on threads of their own.
//!
//! Its frames go into the copy as the copied ones do: placed among the video's by when they're
//! shown, in the segment of the last keyframe decoded at or before that. Frame k of FLAC and ALAC
//! holds the samples from 4,096 × k after the stream's first, and of AAC those from 1,024 × (k - 1),
//! whichever segment the copy starts at. So a restarted copy's frames fall where the from-start
//! copy's do: FLAC's and ALAC's byte for byte, AAC's as nearly as `transcode`'s later runs.

use std::ffi::OsString;
use std::ops::ControlFlow;
use std::thread::Scope;

use pieria_compress as compress;
use pieria_core::Limits;
use pieria_downmix::Levels;
use pieria_fmp4::TrackSetup;
use pieria_probe::{Report, Stream};
use pieria_remux::{Clock, File, Packet, Role, Segmenter, Start, Tracks, each_packet, rescale};

use super::{Muxer, Options};
use crate::convert::mixing;
use crate::transcode::audio::{self, AudioFrame, AudioSetup, Become, Queue, Run, Wanted};
use crate::transcode::hls::audio_track;
use crate::transcode::options::FMP4_AUDIO_OFFSET_MS;
use crate::transcode::setup::{audio_stream, first_sample_ns};
use crate::{Failure, failure};

/// The flags that say what the audio becomes.
#[derive(Debug, Default)]
pub(super) struct Given {
    codec: Option<Become>,
    channels: Option<u8>,
    bit_rate: Option<u32>,
    levels: Option<Levels>,
    compress: Option<compress::Settings>,
}

impl Given {
    /// Takes `flag` if it's one of these; `None` when it isn't, or its value isn't understood.
    pub(super) fn take(&mut self, flag: &str, value: &str) -> Option<()> {
        match flag {
            "--audio-codec" => {
                self.codec = Some(Become::named(value)?);
            }
            "--channels" => {
                self.channels = Some(value.parse().ok().filter(|c| [1, 2, 6].contains(c))?);
            }
            "--audio-bitrate" => {
                self.bit_rate = Some(value.parse().ok().filter(|&k| k > 0)?);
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
            let changes = self.channels.is_some()
                || self.bit_rate.is_some()
                || self.levels.is_some()
                || self.compress.is_some();
            return (!changes && (self.codec.is_none() || audio.is_some())).then_some(None);
        }
        if codec.lossless() && self.bit_rate.is_some() {
            return None;
        }
        let stream = audio.filter(|_| video)?;
        Some(Some(Wanted {
            stream,
            codec,
            channels: self.channels.unwrap_or(2),
            bit_rate: self.bit_rate,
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
    /// first block decoded, which says what the stream is; gives that too.
    pub(super) fn start<'scope>(
        scope: &'scope Scope<'scope, '_>,
        (name, wanted): (&'scope OsString, &'scope Wanted),
        (source, file): (&std::fs::File, &File<'_>),
        report: &Report,
        from_ns: Option<i64>,
    ) -> Result<(Self, AudioSetup), Failure> {
        let zero_ns = first_sample_ns(source, file, audio_stream(report, wanted.stream)?)?;
        let run = Run::beside_copied(zero_ns, from_ns);
        let (mut queue, _) = audio::spawn(scope, name, wanted, (run, zero_ns))?;
        let setup = queue.setup()?;
        let made = Self {
            queue,
            track: audio_track(&setup).map_err(failure)?,
            last: None,
            ended: false,
        };
        Ok((made, setup))
    }

    /// Adds the audio, `setup`, to what `muxer` writes, in the language of `heard`, the stream of
    /// `file` it's made from; gives the clock its frames' times come in.
    pub(super) fn join(
        &self,
        muxer: &mut Muxer,
        (file, heard): (&File<'_>, Option<&Stream>),
        setup: &AudioSetup,
    ) -> Result<Clock, Failure> {
        match (muxer, heard) {
            (Muxer::Fmp4(f), _) => {
                let language = heard.and_then(|a| a.language.as_deref());
                f.add_audio(self.track.clone(), language)
            }
            (Muxer::Ts(t), Some(a)) => t.add_aac((file, a), &setup.config, setup.sample_rate),
            (Muxer::Ts(_), None) => Ok(()),
        }
        .map_err(failure)?;
        Ok(Clock {
            timescale: self.track.timescale,
        })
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

/// What the audio of `o` becomes, if it isn't copied: refused where the copy, `fmp4` or not,
/// can't carry it.
pub(super) fn wanted(o: &Options, fmp4: bool) -> Result<Option<&Wanted>, Failure> {
    let lossless = o.convert.as_ref().map(|w| w.codec.lossless());
    // As `transcode` refuses it: AAC's first frame starts before the audio.
    if fmp4 && lossless == Some(false) && o.offset_ms < FMP4_AUDIO_OFFSET_MS {
        return Err(Failure::new(
            2,
            "AAC in fMP4 needs --offset-ms of 1000 or more",
        ));
    }
    if lossless == Some(true) && !fmp4 {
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
        // A transport stream may be read from a keyframe before.
        if matches!(file, File::Ts(_)) && !(p.keyframe && p.pts == start.keyframe_pts) {
            return Ok(ControlFlow::Continue(()));
        }
        dts = Some(p.dts);
        Ok(ControlFlow::Break(()))
    })
    .map_err(failure)?;
    // A nanosecond early, whichever way it's rounded: the copy drops what comes before exactly.
    Ok(dts.map(|t| rescale(t, clock.timescale, 1_000_000_000).saturating_sub(1)))
}

#[cfg(test)]
mod tests;
