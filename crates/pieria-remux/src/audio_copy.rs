//! An audio track copied beside video that is made anew, as `pieria transcode` copies one: its
//! frames from the file's start, timed as a copy of both tracks times them ([`crate::each_packet`]),
//! and how MPEG-TS or fMP4 describes the track, as [`crate::Ts`] and [`crate::Fmp4`] do.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_fmp4::TrackSetup;
use pieria_probe::Stream;
use pieria_ts::StreamSetup;

use crate::input::mp4;
use crate::sample_times::{Counted, audio_samples, counted_clock};
use crate::ts::AUDIO_PID;
use crate::{Clock, File, Packet, audio_clock, each_audio_packet};

/// How a container describes an audio track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Carried {
    /// As a stream of MPEG-TS, on the packet ID ffmpeg gives a program's audio.
    Ts(StreamSetup),
    /// As a track of fMP4 or MP4, the file's second.
    Mp4(TrackSetup),
}

/// An audio track to copy.
#[derive(Debug, Clone)]
pub struct AudioCopy {
    id: u64,
    carried: Carried,
    stored: Clock,
    /// The rate and samples a frame its times are counted in, where a copy counts them.
    samples: Option<(u32, i64)>,
}

impl AudioCopy {
    /// Sets up copying the audio track `stream` reports from `file` into fMP4 or MP4 (`mp4`), or
    /// else MPEG-TS. A codec the container can't carry is refused. Times are counted in samples
    /// where [`crate::Tracks::audio_samples`] says a copy counts them.
    pub fn new<S: Source + ?Sized>(
        source: &S,
        file: &File<'_>,
        stream: &Stream,
        mp4: bool,
        limits: &Limits,
    ) -> Result<Self, Error> {
        if matches!(file, File::Ts(_)) {
            return Err(Error::Unsupported {
                at: 0,
                what: "copying audio from a transport stream",
            });
        }
        let id = stream.id;
        let carried = if mp4 {
            Carried::Mp4(crate::fmp4::audio_setup(source, file, id, stream, limits)?)
        } else {
            Carried::Ts(StreamSetup {
                pid: AUDIO_PID,
                codec: crate::ts::audio(file, id, stream)?,
                language: crate::ts::language(file, id, stream),
            })
        };
        let counts = match file {
            File::Matroska(_) | File::Asf(_) => true,
            File::Mp4(_) => !mp4,
            // Counted in samples as stored.
            File::Avi(..) | File::Ts(_) | File::Ps(_) => false,
        };
        Ok(Self {
            id,
            carried,
            stored: audio_clock(file, id)?,
            samples: audio_samples(stream).filter(|_| counts),
        })
    }

    /// How the container describes the track.
    pub fn carried(&self) -> &Carried {
        &self.carried
    }

    /// The clock its frames' times come in.
    pub fn clock(&self) -> Clock {
        let counted = counted_clock(self.stored.timescale, self.samples);
        Clock {
            timescale: counted.unwrap_or(self.stored.timescale),
        }
    }

    /// Calls `each` with every frame of the track from the file's start, until the file ends or
    /// `each` says to stop. A frame's presentation time is when it's shown; its decode time, the
    /// one stored, places it among segments.
    pub fn each<S: Source + ?Sized>(
        &self,
        source: &S,
        file: &File<'_>,
        limits: &Limits,
        each: impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
    ) -> Result<(), Error> {
        self.each_near(source, file, limits, None, each)
    }

    /// As [`Self::each`], but frames placed before `from_ns` may be omitted.
    /// MP4 can count their samples from its index alone. A caller still
    /// filters frames by their placement for other inputs.
    pub fn each_near<S: Source + ?Sized>(
        &self,
        source: &S,
        file: &File<'_>,
        limits: &Limits,
        from_ns: Option<i64>,
        mut each: impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
    ) -> Result<(), Error> {
        let samples = self.samples;
        let mut counted = samples.and_then(|s| Counted::new(self.stored.timescale, s));
        if let (File::Mp4(movie), Some(start)) = (file, from_ns) {
            let timing = mp4::Timing {
                counted: counted.as_mut(),
                from: Some((start, self.clock())),
            };
            return mp4::audio(source, movie, self.id, limits, timing, &mut each);
        }
        each_audio_packet(source, file, self.id, limits, |mut packet| {
            if let Some(c) = &mut counted {
                c.count(&mut packet);
            }
            each(packet)
        })
    }
}
