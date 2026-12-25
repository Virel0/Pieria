//! `--audio-codec flac` and `alac`: the stream decoded, cut, folded down and compressed as for
//! AAC, then encoded without loss as `pieria convert` encodes it, in frames of 4,096 samples, as
//! Melete asks ffmpeg for: integers of up to 16 bits as 16, wider ones and floats as 24 (ALAC
//! keeps 32-bit integers whole), at the source's rate.
//!
//! Frame k holds the samples from `k × 4,096` after the first segment's start. A run from a later
//! segment starts on that grid, and a frame depends on nothing but its samples and, in FLAC, its
//! number, so its frames are the full run's byte for byte. Where the audio is compressed, whose
//! gain follows what came before, the compressor gets a run-in as AAC's encoder does
//! ([`super::start::RUN_IN`]).

use std::ffi::OsString;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::mpsc::SyncSender;

use pieria_alac as alac;
use pieria_audio::Audio;
use pieria_core::audio::{Block, FloatBlock};
use pieria_core::{Error, Limits, Threads};
use pieria_downmix::Levels;
use pieria_flac as flac;
use pieria_fmp4::{AudioCodec, SampleEntry, TrackSetup, setup};
use pieria_remux::Carried;

use super::super::hls::ticks;
use super::start::RUN_IN;
use super::{AudioFrame, AudioSetup, Become, Described, Message, Run, Wanted, shape};
use crate::convert::compressing::Compressing;
use crate::convert::mixing::{self, Mixing};
use crate::convert::samples::{Shape, convert};
use crate::{Failure, failure, open};

/// The samples a frame holds.
pub(super) const FRAME: u32 = 4096;

/// Decodes the stream and encodes `run`'s frames, sending the setup and each frame on `send`.
pub(super) fn encode(
    name: &OsString,
    wanted: &Wanted,
    (run, zero_ns): (Run, i64),
    send: &SyncSender<Message>,
) -> Result<(), Failure> {
    let source = open(name)?;
    let mut job = Job::new(wanted, (run, zero_ns));
    let mut refused: Option<Failure> = None;
    let decoded = pieria_audio::each_block_threaded(
        &source,
        Some(wanted.stream),
        &Limits::default(),
        Threads::ONE,
        |audio, speakers| match job.block(audio, speakers, send) {
            Ok(flow) => Ok(flow),
            Err(f) => {
                refused = Some(f);
                Ok(ControlFlow::Break(()))
            }
        },
    );
    if let Some(f) = refused {
        return Err(f);
    }
    decoded.map_err(failure)?;
    job.finish(send)
}

/// Where a run cuts its audio, in samples at the source's rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Start {
    /// Samples before the full run's first: dropped by every run.
    before: u64,
    /// Samples dropped before the rest are folded down and compressed: `before`, and in a later
    /// run those before its run-in.
    cut: u64,
    /// Samples dropped once compressed, before the encoder's first frame.
    trim: u64,
    /// The number of the encoder's first frame on the full run's grid.
    frame: u64,
    /// When that frame is shown, on the file's timeline.
    shown: i64,
}

impl Start {
    /// Where `run` starts, the stream's first sample at `zero_ns`, decoded at `rate` Hz, with a
    /// run-in of `run_in` samples.
    fn of(run: Run, zero_ns: i64, (rate, run_in): (u32, u64)) -> Self {
        let before = ticks(run.from_ns.saturating_sub(zero_ns).max(0), rate);
        let before = u64::try_from(before).unwrap_or(0);
        let start = ticks(run.from_ns.max(zero_ns), rate);
        let after = run
            .later_ns
            .map_or(0, |later| ticks(later, rate).saturating_sub(start));
        // The frame that holds the later segment's start: it's left out where it's shown before.
        let frame = u64::try_from(after).unwrap_or(0) / u64::from(FRAME);
        let at = frame * u64::from(FRAME);
        let trim = run_in.min(at);
        Self {
            before,
            cut: before + (at - trim),
            trim,
            frame,
            shown: start.saturating_add(i64::try_from(at).unwrap_or(i64::MAX)),
        }
    }
}

/// The conversion under way.
pub(super) struct Job<'w> {
    wanted: &'w Wanted,
    run: Run,
    zero_ns: i64,
    start: Option<Start>,
    /// Samples decoded so far.
    seen: u64,
    /// The channels and rate decoded, once the first block came.
    source: Option<(u8, u32)>,
    mixing: Option<Mixing>,
    compressing: Option<Compressing>,
    /// Samples still to drop before the encoder's first frame.
    trim: u64,
    kept: Kept,
    trimmed: Kept,
    /// The block in the codec's channel order and bit depth.
    planar: Vec<i32>,
    started: Option<Started>,
}

/// The encoder, once the first block has given the stream's shape.
struct Started {
    shape: Shape,
    encoder: Encoder,
    setup: AudioSetup,
    /// When the next frame is shown, in samples.
    next: i64,
    later_ns: Option<i64>,
}

enum Encoder {
    Flac(Box<flac::Encoder>),
    Alac(Box<alac::Encoder>),
}

impl<'w> Job<'w> {
    pub(super) fn new(wanted: &'w Wanted, (run, zero_ns): (Run, i64)) -> Self {
        Self {
            wanted,
            run,
            zero_ns,
            start: None,
            seen: 0,
            source: None,
            mixing: None,
            compressing: wanted.compress.map(Compressing::new),
            trim: 0,
            kept: Kept::default(),
            trimmed: Kept::default(),
            planar: Vec::new(),
            started: None,
        }
    }

    /// Takes one decoded block: drops what comes before the cut, folds, compresses and encodes
    /// the rest, sending the frames it completes. Breaks off when nobody listens any more.
    pub(super) fn block(
        &mut self,
        audio: &Audio<'_>,
        speakers: &[u32],
        send: &SyncSender<Message>,
    ) -> Result<ControlFlow<()>, Failure> {
        let (channels, rate) = shape(audio);
        if *self.source.get_or_insert((channels, rate)) != (channels, rate) {
            return Err(changed());
        }
        let start = match self.start {
            Some(start) => start,
            None => {
                let frames = if self.compressing.is_some() {
                    RUN_IN
                } else {
                    0
                };
                let run_in = frames * u64::from(super::FRAME);
                let start = Start::of(self.run, self.zero_ns, (rate, run_in));
                self.trim = start.trim;
                *self.start.insert(start)
            }
        };
        let len = audio.len();
        let seen = self.seen;
        self.seen += len as u64;
        let skip = usize::try_from(start.cut.saturating_sub(seen))
            .unwrap_or(usize::MAX)
            .min(len);
        // A later run that starts past the audio's end still says what the stream is where the
        // full run has audio, so both end alike: with no frames in these segments.
        let full_has_audio = seen + len as u64 > start.before;
        if skip == len && (self.started.is_some() || !full_has_audio) {
            return Ok(ControlFlow::Continue(()));
        }
        if self.mixing.is_none() && channels > self.wanted.channels {
            let to = mixing::layout(&self.wanted.channels.to_string())
                .ok_or_else(|| Failure::new(2, "--channels takes 1, 2 or 6"))?;
            let levels = self.wanted.levels.unwrap_or(Levels::DEFAULT);
            self.mixing = Some(Mixing::new(to, levels));
        }
        let audio = self.kept.after(*audio, skip);
        let (audio, speakers) = match (&mut self.compressing, &mut self.mixing) {
            (Some(c), mixing) => c.apply(&audio, speakers, mixing.as_mut())?,
            (None, Some(m)) => m.apply(&audio, speakers)?.unwrap_or((audio, speakers)),
            (None, None) => (audio, speakers),
        };
        let trim = usize::try_from(self.trim)
            .unwrap_or(usize::MAX)
            .min(audio.len());
        self.trim -= trim as u64;
        let audio = self.trimmed.after(audio, trim);
        let started = match &mut self.started {
            Some(s) => s,
            None => {
                let later_ns = self.run.later_ns;
                let made = Started::new(self.wanted.codec, &audio, speakers, (start, later_ns))?;
                if send.send(Message::Setup(made.setup.clone())).is_err() {
                    return Ok(ControlFlow::Break(()));
                }
                self.started.insert(made)
            }
        };
        started.push(&audio, speakers, (&mut self.planar, send))
    }

    /// Encodes what's still held and sends the last frame.
    pub(super) fn finish(self, send: &SyncSender<Message>) -> Result<(), Failure> {
        let started = self
            .started
            .ok_or_else(|| Failure::new(4, "an audio stream with nothing after the start"))?;
        started.finish(send)
    }
}

impl Started {
    /// The encoder of `codec` for blocks like `audio`, whose channels feed `speakers`, its first
    /// frame where `start` says, the frames shown before `later_ns` left out.
    fn new(
        codec: Become,
        audio: &Audio<'_>,
        speakers: &[u32],
        (start, later_ns): (Start, Option<i64>),
    ) -> Result<Self, Failure> {
        let limits = Limits::default();
        let shape = shape_of(codec, audio, speakers)?;
        let (rate, channels, depth) = (shape.sample_rate, shape.channels, shape.depth);
        let (encoder, described) = if codec == Become::Alac {
            let settings = alac::Settings::new(rate, channels, depth);
            let encoder = alac::Encoder::new(settings, &limits).map_err(failure)?;
            let config = encoder.config().atom().to_vec();
            (
                Encoder::Alac(Box::new(encoder)),
                AudioCodec::Alac { config },
            )
        } else {
            let mut settings = flac::Settings::new(rate, channels, depth);
            settings.block_size = FRAME as u16;
            let number = u32::try_from(start.frame).unwrap_or(u32::MAX);
            let encoder = flac::Encoder::new(settings, &limits).map_err(failure)?;
            let encoder = encoder.numbered_from(number);
            let private = flac::codec_private(&encoder.stream_info());
            let dfla = setup::dfla(&private).map_err(failure)?;
            (Encoder::Flac(Box::new(encoder)), AudioCodec::Flac { dfla })
        };
        let track = TrackSetup {
            id: super::super::hls::AUDIO_ID,
            timescale: rate,
            language: None,
            entry: SampleEntry::Audio {
                sample_rate: rate,
                channels: u16::from(channels),
                sample_size: u16::from(depth),
                codec: described,
            },
            extra: Vec::new(),
        };
        let setup = AudioSetup {
            config: [0; 2],
            sample_rate: rate,
            channels,
            bit_rate: 0,
            described: Some(Arc::new(Described {
                carried: Carried::Mp4(track),
                clock: rate,
                aac: false,
            })),
        };
        Ok(Self {
            shape,
            encoder,
            setup,
            next: start.shown,
            later_ns,
        })
    }

    /// Encodes `audio`, converted into `planar`, sending the frames it completes.
    fn push(
        &mut self,
        audio: &Audio<'_>,
        speakers: &[u32],
        (planar, send): (&mut Vec<i32>, &SyncSender<Message>),
    ) -> Result<ControlFlow<()>, Failure> {
        let codec = match self.encoder {
            Encoder::Flac(_) => Become::Flac,
            Encoder::Alac(_) => Become::Alac,
        };
        if shape_of(codec, audio, speakers)? != self.shape {
            return Err(changed());
        }
        convert(audio, &self.shape, planar);
        let block = Block {
            sample_rate: self.shape.sample_rate,
            bits_per_sample: self.shape.depth,
            channels: self.shape.channels,
            len: audio.len(),
            samples: planar,
        };
        let mut sent = Sent {
            setup: &self.setup,
            next: &mut self.next,
            later_ns: self.later_ns,
            send,
        };
        let pushed = match &mut self.encoder {
            Encoder::Flac(e) => e.push(&block, |f| sent.frame(f.data, f.samples)),
            Encoder::Alac(e) => e.push(&block, |f| sent.frame(f.data, f.samples)),
        };
        match pushed {
            Ok(()) => Ok(ControlFlow::Continue(())),
            // The other end stopped listening: the transcode stopped.
            Err(Error::Thread) => Ok(ControlFlow::Break(())),
            Err(e) => Err(failure(e)),
        }
    }

    fn finish(mut self, send: &SyncSender<Message>) -> Result<(), Failure> {
        let mut sent = Sent {
            setup: &self.setup,
            next: &mut self.next,
            later_ns: self.later_ns,
            send,
        };
        let finished = match self.encoder {
            Encoder::Flac(e) => e.finish(|f| sent.frame(f.data, f.samples)).map(drop),
            Encoder::Alac(e) => e.finish(|f| sent.frame(f.data, f.samples)).map(drop),
        };
        match finished {
            Ok(()) | Err(Error::Thread) => Ok(()),
            Err(e) => Err(failure(e)),
        }
    }
}

/// Where the frames going out stand.
struct Sent<'a> {
    setup: &'a AudioSetup,
    next: &'a mut i64,
    later_ns: Option<i64>,
    send: &'a SyncSender<Message>,
}

impl Sent<'_> {
    /// Sends a frame of `samples` samples shown next, unless a later run starts after it;
    /// [`Error::Thread`] when nobody listens any more.
    fn frame(&mut self, data: &[u8], samples: u32) -> Result<(), Error> {
        let frame = AudioFrame {
            samples: *self.next,
            placed: *self.next,
            lasts: i64::from(samples),
            data: data.to_vec(),
        };
        *self.next += i64::from(samples);
        if self
            .later_ns
            .is_some_and(|later| !self.setup.from(&frame, later))
        {
            return Ok(());
        }
        self.send
            .send(Message::Frame(frame))
            .map_err(|_| Error::Thread)
    }
}

fn shape_of(codec: Become, audio: &Audio<'_>, speakers: &[u32]) -> Result<Shape, Failure> {
    match codec {
        Become::Alac => Shape::of(audio, speakers),
        _ => Shape::flac(audio, speakers),
    }
}

fn changed() -> Failure {
    Failure::new(4, "audio whose channels, depth or rate change midway")
}

/// Room for a block without its first samples.
#[derive(Default)]
struct Kept {
    ints: Vec<i32>,
    floats: Vec<f32>,
}

impl Kept {
    /// `audio` without each channel's first `skip` samples, copied where there are any.
    fn after<'a>(&'a mut self, audio: Audio<'a>, skip: usize) -> Audio<'a> {
        if skip == 0 {
            return audio;
        }
        match audio {
            Audio::Int(b) => {
                without(b.samples, (b.len, skip), &mut self.ints);
                Audio::Int(Block {
                    len: b.len - skip,
                    samples: &self.ints,
                    ..b
                })
            }
            Audio::Float(b) => {
                without(b.samples, (b.len, skip), &mut self.floats);
                Audio::Float(FloatBlock {
                    len: b.len - skip,
                    samples: &self.floats,
                    ..b
                })
            }
        }
    }
}

/// `samples`, planar with `len` a channel, without each channel's first `skip`, into `out`.
fn without<T: Copy>(samples: &[T], (len, skip): (usize, usize), out: &mut Vec<T>) {
    out.clear();
    for channel in samples.chunks_exact(len.max(1)) {
        out.extend_from_slice(channel.get(skip..).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests;
