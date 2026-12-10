//! Where the frames go: an M4A file through the writer `pieria convert` uses for ALAC, its sample
//! description holding the AudioSpecificConfig, every frame a sample of 1,024 ticks at the sample
//! rate but the last, and an edit list skipping the encoder's delay, as ffmpeg writes AAC in MP4
//! (`docs/observations/m4a-writing.md`); or an ADTS stream, the frames with their headers one
//! after another.

use std::fs::File;
use std::io::{BufWriter, Write};

use pieria_aac::encoder::{DELAY, Rate, Settings};
use pieria_core::Error;
use pieria_fmp4::setup::{esds, object_type};
use pieria_fmp4::{AudioCodec, SampleEntry, Tag, TrackSetup};

use crate::Failure;
use crate::m4a::M4a;

/// Samples a frame lasts.
const FRAME: u32 = 1024;

/// The file being written.
pub(super) enum Output {
    /// An M4A file, the stream's settings once known, and why writing failed if it did.
    M4a(M4a, Option<Settings>, Option<Failure>),
    /// An ADTS stream, and why writing failed if it did.
    Adts(BufWriter<File>, Option<std::io::ErrorKind>),
}

impl Output {
    /// Takes the stream's settings.
    pub(super) fn start(&mut self, settings: &Settings) {
        if let Output::M4a(_, s, _) = self {
            *s = Some(*settings);
        }
    }

    /// Writes a frame; a failure is kept for [`failure`](Output::failure), and stops the job.
    pub(super) fn frame(&mut self, frame: &[u8]) -> Result<(), Error> {
        match self {
            Output::M4a(m4a, _, failed) => m4a.frame(frame).map_err(|f| {
                *failed = Some(f);
                Error::Thread
            }),
            Output::Adts(file, failed) => file.write_all(frame).map_err(|e| {
                *failed = Some(e.kind());
                Error::Thread
            }),
        }
    }

    /// Why writing failed, if it did.
    pub(super) fn failure(&mut self) -> Option<Failure> {
        match self {
            Output::M4a(_, _, failed) => failed.take(),
            Output::Adts(_, failed) => failed
                .take()
                .map(|kind| Failure::new(1, format!("can't write the output: {kind}"))),
        }
    }

    /// Ends the file, whose encoder was given `fed` samples per channel, with `tags`.
    pub(super) fn end(self, fed: u64, tags: &[Tag]) -> Result<(), Failure> {
        match self {
            Output::Adts(mut file, _) => file
                .flush()
                .map_err(|e| Failure::new(1, format!("can't write the output: {}", e.kind()))),
            Output::M4a(m4a, Some(settings), _) => finish(m4a, &settings, fed, tags),
            Output::M4a(..) => Err(Failure::new(4, "a stream without audio")),
        }
    }
}

/// Writes the movie box: one track whose edit skips the encoder's delay and lasts the `fed`
/// samples given, the last frame lasting only as long as the audio left after the others; its
/// `esds` gives the bit rate asked for as the peak, as ffmpeg's does, and the frames' own as the
/// average; every frame is in a roll group of -1, as ffmpeg writes it.
fn finish(mut m4a: M4a, settings: &Settings, fed: u64, tags: &[Tag]) -> Result<(), Failure> {
    let rate = settings.sample_rate;
    let seconds = (fed.max(1) as f64) / f64::from(rate);
    let average = (m4a.bytes() as f64 * 8.0 / seconds).round() as u32;
    let peak = match settings.rate {
        Rate::Constant(bits) | Rate::Average(bits) => bits,
        Rate::Quality(_) => 0,
    };
    let config = settings.audio_specific_config();
    let esds = esds(1, object_type::AAC, peak, average, Some(&config)).map_err(crate::failure)?;
    let track = TrackSetup {
        id: 1,
        timescale: rate,
        language: None,
        entry: SampleEntry::Audio {
            sample_rate: rate,
            channels: u16::from(settings.channels),
            sample_size: 16,
            codec: AudioCodec::Mp4a { esds },
        },
        extra: Vec::new(),
    };
    let earlier = (m4a.frames() as u64).saturating_sub(1) * u64::from(FRAME);
    let last = (fed + DELAY as u64)
        .saturating_sub(earlier)
        .clamp(1, u64::from(FRAME));
    // Each frame overlaps the one before, so decoding starts a frame early: without the group,
    // AudioToolbox ignores the edit list.
    m4a.roll(-1);
    m4a.finish(&track, FRAME, last as u32, DELAY as u32, tags)
}
