//! The encoded frames in an MP4 file, through the M4A writer `pieria convert` uses for ALAC: the
//! frames as they come, then the movie box, its sample description made from the first frame,
//! every frame a sample of 1,536 ticks at the sample rate.

use pieria_ac3::{FRAME_SAMPLES, Kind, Settings};
use pieria_core::Error;
use pieria_fmp4::{AudioCodec, SampleEntry, TrackSetup, setup};

use crate::Failure;
use crate::m4a::M4a;

/// Writes the frames as they come.
pub(super) struct Writer {
    m4a: M4a,
    /// The stream's kind, rate and channels, once the encoder is set up.
    stream: Option<(Kind, u32, u16)>,
    /// The sample description, from the first frame.
    codec: Option<AudioCodec>,
    failed: Option<Failure>,
}

impl Writer {
    pub(super) fn new(m4a: M4a) -> Self {
        Self {
            m4a,
            stream: None,
            codec: None,
            failed: None,
        }
    }

    /// Takes the stream's settings.
    pub(super) fn start(&mut self, settings: &Settings) {
        let channels = settings.layout.channels() as u16;
        self.stream = Some((settings.kind, settings.sample_rate, channels));
    }

    /// Appends a frame; a failure is kept for [`failure`](Writer::failure), and stops the job.
    pub(super) fn frame(&mut self, frame: &[u8]) -> Result<(), Error> {
        if self.codec.is_none() {
            self.codec = Some(match self.stream.map(|s| s.0) {
                Some(Kind::Ac3) => AudioCodec::Ac3 {
                    dac3: setup::dac3(frame)?,
                },
                _ => AudioCodec::Eac3 {
                    dec3: setup::dec3(frame)?,
                },
            });
        }
        self.m4a.frame(frame).map_err(|f| {
            self.failed = Some(f);
            Error::Thread
        })
    }

    /// Why writing failed, if it did.
    pub(super) fn failure(&mut self) -> Option<Failure> {
        self.failed.take()
    }

    /// Writes the movie box and ends the file.
    pub(super) fn finish(self) -> Result<(), Failure> {
        let (Some((_, sample_rate, channels)), Some(codec)) = (self.stream, self.codec) else {
            return Err(Failure::new(4, "a stream without audio"));
        };
        let track = TrackSetup {
            id: 1,
            timescale: sample_rate,
            language: None,
            entry: SampleEntry::Audio {
                sample_rate,
                channels,
                sample_size: 16,
                codec,
            },
            extra: Vec::new(),
        };
        let length = FRAME_SAMPLES as u32;
        self.m4a.finish(&track, length, length, &[])
    }
}
