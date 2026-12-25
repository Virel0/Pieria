//! `pieria transcode`'s audio: one stream decoded, cut where the first segment starts, folded
//! down and compressed where asked (as `pieria convert` folds and compresses), resampled to a
//! rate AAC has where it has another, and encoded to AAC LC, on a thread of its own; or encoded
//! without loss to FLAC or ALAC ([`lossless`]), or copied as it is ([`copying`]).
//!
//! The stream is decoded from its start, as `pieria-audio` decodes, and the samples before the
//! first segment's start dropped. Its first sample is shown at its time zero: the timestamp of
//! a Matroska track's first block, the start of an MP4 file's presentation, or a transport
//! stream's first presentation time, whose later ones are followed too ([`timeline`]). Frame k of the
//! encoder is then shown at that sample's time plus `k × 1,024` samples, less the encoder's
//! delay, as ffmpeg's AAC frames start 1,024 samples before the audio they carry.
//!
//! A run from a later segment keeps those frames' times but converts only a run-in before its
//! own segment, and leaves the run-in's frames out ([`start`]): its frames fall where the full
//! run's do, and their bytes are the full run's where the run-in brings the compressor's gain,
//! the resampler's place and the encoder's saved bits and average entropy to the full run's.

use std::ffi::OsString;
use std::ops::ControlFlow;
use std::sync::mpsc::{self, SyncSender};
use std::thread::{self, Scope, ScopedJoinHandle};

use pieria_aac::encoder::{DELAY, Encoder, Rate, Settings};
use pieria_audio::Audio;
use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits};
use pieria_downmix::Levels;
use pieria_resample::Resampler;

use super::hls::ticks;
use crate::aac::layout;
use crate::convert::compressing::Compressing;
use crate::convert::mixing::{self, Mixing};
use crate::{Failure, failure, open};

/// AAC frames made ahead of the segments.
const AUDIO_AHEAD: usize = 512;
/// Frames copied, or encoded without loss, ahead of the segments: these are larger, a lossless
/// one of 5.1 sound up to 74 KB.
const FRAMES_AHEAD: usize = 128;

mod copying;
mod lossless;
mod queue;
mod setup;
mod start;
mod timeline;

pub(crate) use copying::Copying;
pub(crate) use queue::Queue;
pub(crate) use setup::{AudioFrame, AudioSetup, Become, Described};
use start::{Kept, RUN_IN, Start, trim_block};
use timeline::Timeline;

/// The samples an AAC frame holds.
pub(crate) const FRAME: u32 = 1024;

/// The audio asked for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Wanted {
    /// The stream, by its place in the probe's report.
    pub(crate) stream: usize,
    pub(crate) codec: Become,
    /// The most channels: 1, 2 or 6.
    pub(crate) channels: u8,
    /// Kilobits per second; by default 192 up to two channels and 384 above, as Melete asks.
    pub(crate) bit_rate: Option<u32>,
    /// The fold-down's levels.
    pub(crate) levels: Option<Levels>,
    pub(crate) compress: Option<pieria_compress::Settings>,
}

/// What the audio thread hands over: the setup once the first block is in, each frame, then how
/// the stream ended.
#[derive(Debug)]
pub(crate) enum Message {
    Setup(AudioSetup),
    Frame(AudioFrame),
    End(Result<(), Failure>),
}

/// Where a run's audio is cut, and where its own frames start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Run {
    /// The first segment's start, whichever segment the run starts at: the frames count from
    /// there, so every run's frames fall where the full run's do.
    pub(crate) from_ns: i64,
    /// For a run from a later segment, that segment's start: the frames shown before it
    /// belong to earlier segments and aren't sent.
    pub(crate) later_ns: Option<i64>,
    /// For a run from a later segment, the frames encoded and left out before the first it
    /// sends ([`start`]).
    pub(crate) run_in: u64,
}

impl Run {
    /// A run from segment `from` of those starting at `starts`.
    pub(crate) fn of(starts: &[i64], from: usize) -> Self {
        Self {
            from_ns: starts.first().copied().unwrap_or(0),
            later_ns: starts.get(from).copied().filter(|_| from > 0),
            run_in: RUN_IN,
        }
    }
}

/// Starts a thread in `scope` that decodes and encodes the audio of the file named `name` as
/// `wanted` asks for `run`, the stream's first sample being at `zero_ns` on the file's
/// timeline; gives the queue its frames come through, and the thread. A stream to copy is read by
/// [`Copying::spawn`] instead.
pub(crate) fn spawn<'scope>(
    scope: &'scope Scope<'scope, '_>,
    name: &'scope OsString,
    wanted: &'scope Wanted,
    (run, zero_ns): (Run, i64),
) -> Result<(Queue, ScopedJoinHandle<'scope, ()>), Failure> {
    let ahead = match wanted.codec.lossless() {
        true => FRAMES_AHEAD,
        false => AUDIO_AHEAD,
    };
    let (send, frames) = mpsc::sync_channel(ahead);
    let spawned = thread::Builder::new()
        .spawn_scoped(scope, move || produce(name, wanted, (run, zero_ns), &send));
    let thread = spawned.map_err(|_| failure(Error::Thread))?;
    Ok((Queue::of(run, frames), thread))
}

/// Decodes and encodes the audio as [`spawn`] says, sending what it makes on `send`. Stops
/// early, without an error, if nobody is listening any more.
pub(crate) fn produce(
    name: &OsString,
    wanted: &Wanted,
    (run, zero_ns): (Run, i64),
    send: &SyncSender<Message>,
) {
    let ended = match wanted.codec.lossless() {
        true => lossless::encode(name, wanted, (run, zero_ns), send),
        false => encode(name, wanted, (run, zero_ns), send),
    };
    // Nobody may be listening: then nothing needs to know.
    let _ = send.send(Message::End(ended));
}

fn encode(
    name: &OsString,
    wanted: &Wanted,
    (run, zero_ns): (Run, i64),
    send: &SyncSender<Message>,
) -> Result<(), Failure> {
    let mut job = Job::of(wanted, (run, zero_ns));
    let mut block = |audio: &Audio<'_>, speakers: &[u32]| job.block(audio, speakers, send);
    decoded(name, wanted.stream, &mut block)?;
    job.finish(send).map(|_| ())
}

/// What takes decoded blocks, with the speakers their channels feed.
type Take<'a> = dyn FnMut(&Audio<'_>, &[u32]) -> Result<ControlFlow<()>, Failure> + 'a;

/// Hands `block` stream `stream` of the file named `name`, decoded from its start, each block
/// where the file says it's shown ([`timeline`]); stops where it breaks off or fails.
fn decoded(name: &OsString, stream: usize, block: &mut Take<'_>) -> Result<(), Failure> {
    let source = open(name)?;
    let limits = Limits::default();
    let mut timeline = Timeline::default();
    let mut refused: Option<Failure> = None;
    let each = |audio: &Audio<'_>, speakers: &[u32], stated: Option<u64>| {
        let placed = timeline.place(audio, stated, &mut |audio| block(audio, speakers));
        placed.or_else(|f| {
            refused = Some(f);
            Ok(ControlFlow::Break(()))
        })
    };
    let ended = pieria_audio::each_block_stated(&source, Some(stream), &limits, each);
    match refused {
        Some(f) => Err(f),
        None => ended.map(drop).map_err(failure),
    }
}

/// The conversion under way.
struct Job<'w> {
    wanted: &'w Wanted,
    run: Run,
    zero_ns: i64,
    /// Where the samples are cut and the encoder starts, once the first block gave the rate.
    start: Option<Start>,
    /// Samples at the source's rate decoded so far.
    seen: u64,
    /// The channels and rate decoded, once the first block came: the fold-down is made for
    /// them.
    source: Option<(u8, u32)>,
    mixing: Option<Mixing>,
    compressing: Option<Compressing>,
    started: Option<Started>,
    floats: Vec<f32>,
}

/// The encoder, once the first block has given the stream's shape.
struct Started {
    /// The channels and rate decoded.
    shape: (u8, u32),
    /// For each of the encoder's channels, the channel that feeds it.
    order: Vec<usize>,
    planar: Vec<f32>,
    resampler: Option<Resampler>,
    /// Resampled samples still to drop before the encoder's first frame.
    trim: u64,
    trimmed: Vec<f32>,
    encoder: Encoder,
    clock: Clock,
}

/// Where the frames going out stand.
struct Clock {
    setup: AudioSetup,
    /// When the next frame is shown, in samples of the encoder's rate.
    next: i64,
    /// Where a run from a later segment starts: the frames shown before it aren't sent.
    later_ns: Option<i64>,
}

impl<'w> Job<'w> {
    /// A job cutting at `from_ns` and sending every frame.
    #[cfg(test)]
    fn new(wanted: &'w Wanted, (from_ns, zero_ns): (i64, i64)) -> Self {
        let run = Run {
            from_ns,
            later_ns: None,
            run_in: RUN_IN,
        };
        Self::of(wanted, (run, zero_ns))
    }

    /// A job for `run`: on the frames of a run from its first segment, sending its own.
    fn of(wanted: &'w Wanted, (run, zero_ns): (Run, i64)) -> Self {
        Self {
            wanted,
            run,
            zero_ns,
            start: None,
            seen: 0,
            source: None,
            mixing: None,
            compressing: wanted.compress.map(Compressing::new),
            started: None,
            floats: Vec::new(),
        }
    }

    /// Takes one decoded block: drops what comes before the cut, folds, compresses and encodes
    /// the rest, sending the frames it completes. Breaks off when nobody listens any more.
    fn block(
        &mut self,
        audio: &Audio<'_>,
        speakers: &[u32],
        send: &SyncSender<Message>,
    ) -> Result<ControlFlow<()>, Failure> {
        let (channels, rate) = shape(audio);
        if *self.source.get_or_insert((channels, rate)) != (channels, rate) {
            return Err(Failure::new(
                4,
                "audio whose channels or rate change midway",
            ));
        }
        let (run, zero_ns) = (self.run, self.zero_ns);
        let start = *self.start.get_or_insert_with(|| {
            Start::of(run, zero_ns, run.run_in, (rate, layout::rate_for(rate)))
        });
        let len = audio.len();
        let seen = self.seen;
        self.seen += len as u64;
        let skip = usize::try_from(start.cut.saturating_sub(seen))
            .unwrap_or(usize::MAX)
            .min(len);
        // A later run whose run-in starts past the audio's end still sets the encoder up where
        // the full run has audio, so both end alike: with no frames in these segments.
        let full_has_audio = seen + len as u64 > start.before;
        if skip == len && (self.started.is_some() || !full_has_audio) {
            return Ok(ControlFlow::Continue(()));
        }
        floats(audio, skip, &mut self.floats);
        let block = FloatBlock {
            sample_rate: rate,
            channels,
            len: len - skip,
            samples: &self.floats,
        };
        if self.mixing.is_none() && usize::from(channels) > usize::from(self.wanted.channels) {
            let to = mixing::layout(&self.wanted.channels.to_string())
                .ok_or_else(|| Failure::new(2, "--channels takes 1, 2 or 6"))?;
            self.mixing = Some(Mixing::new(
                to,
                self.wanted.levels.unwrap_or(Levels::DEFAULT),
            ));
        }
        let floated = Audio::Float(block);
        let (audio, speakers) = match (&mut self.compressing, &mut self.mixing) {
            (Some(c), mixing) => c.apply(&floated, speakers, mixing.as_mut())?,
            (None, Some(m)) => m.apply(&floated, speakers)?.unwrap_or((floated, speakers)),
            (None, None) => (floated, speakers),
        };
        let Audio::Float(block) = audio else {
            return Err(Failure::new(5, "audio that didn't stay floats"));
        };
        let started = match &mut self.started {
            Some(s) => s,
            None => {
                let times = (run.from_ns.max(zero_ns), run.later_ns);
                let made = Started::new(self.wanted, &block, speakers, (times, start), send)?;
                self.started.insert(made)
            }
        };
        started.push(&block, send)
    }

    /// Encodes what's still held and sends the last frames; gives how many frames were encoded,
    /// those of a run-in with them.
    fn finish(self, send: &SyncSender<Message>) -> Result<u64, Failure> {
        match self.started {
            Some(s) => s.finish(send),
            None => Err(Failure::new(
                4,
                "an audio stream with nothing after the start",
            )),
        }
    }
}

impl Started {
    /// The encoder for blocks like `block`, whose channels feed `speakers`, the full run's first
    /// sample shown at `start_ns`, the frames shown before `later_ns` left out, started at
    /// `start`; sends the setup.
    fn new(
        wanted: &Wanted,
        block: &FloatBlock<'_>,
        speakers: &[u32],
        ((start_ns, later_ns), start): ((i64, Option<i64>), Start),
        send: &SyncSender<Message>,
    ) -> Result<Self, Failure> {
        let limits = Limits::default();
        let order = layout::of(speakers).ok_or_else(|| {
            Failure::new(4, "can't encode AAC from channels other than mono to 5.1")
        })?;
        let channels = u8::try_from(order.len()).unwrap_or(u8::MAX);
        let mut settings = Settings::new(layout::rate_for(block.sample_rate), channels);
        let kbps = wanted
            .bit_rate
            .unwrap_or(if channels > 2 { 384 } else { 192 });
        let least = 8000 * u32::from(channels);
        let bits = kbps
            .saturating_mul(1000)
            .clamp(least, settings.most_bit_rate());
        settings.rate = Rate::Average(bits);
        let encoder = Encoder::new(settings, &limits)
            .map_err(failure)?
            .numbered_from(start.frame);
        let resampler = (block.sample_rate != settings.sample_rate)
            .then(|| Resampler::new(block.sample_rate, settings.sample_rate, channels, &limits))
            .transpose()
            .map_err(failure)?;
        let setup = AudioSetup {
            config: settings.audio_specific_config(),
            sample_rate: settings.sample_rate,
            channels,
            bit_rate: bits,
            described: None,
        };
        if send.send(Message::Setup(setup.clone())).is_err() {
            return Err(Failure::new(1, "the transcode stopped"));
        }
        let delay = i64::try_from(DELAY).unwrap_or(0);
        let first = i64::try_from(start.frame).unwrap_or(0) * i64::from(FRAME);
        Ok(Self {
            shape: (block.channels, block.sample_rate),
            order,
            planar: Vec::new(),
            resampler,
            trim: start.trim,
            trimmed: Vec::new(),
            encoder,
            clock: Clock {
                setup,
                next: ticks(start_ns, settings.sample_rate) - delay + first,
                later_ns,
            },
        })
    }

    /// Encodes `block`, sending the frames it completes.
    fn push(
        &mut self,
        block: &FloatBlock<'_>,
        send: &SyncSender<Message>,
    ) -> Result<ControlFlow<()>, Failure> {
        if (block.channels, block.sample_rate) != self.shape {
            return Err(Failure::new(
                4,
                "audio whose channels or rate change midway",
            ));
        }
        self.planar.clear();
        for &c in &self.order {
            let at = c * block.len;
            let channel = block.samples.get(at..at + block.len).unwrap_or_default();
            self.planar.extend_from_slice(channel);
        }
        let ordered = FloatBlock {
            sample_rate: block.sample_rate,
            channels: u8::try_from(self.order.len()).unwrap_or(u8::MAX),
            len: block.len,
            samples: &self.planar,
        };
        let (encoder, next) = (&mut self.encoder, &mut self.clock);
        let (trim, trimmed) = (&mut self.trim, &mut self.trimmed);
        let pushed = match &mut self.resampler {
            Some(r) => r.push(&ordered, &mut |b| {
                let b = trim_block(b, trim, trimmed);
                encoder.push(&b, |frame| sent(send, next, frame))
            }),
            None => encoder.push(&ordered, |frame| sent(send, next, frame)),
        };
        match pushed {
            Ok(()) => Ok(ControlFlow::Continue(())),
            // The other end stopped listening: the transcode stopped.
            Err(Error::Thread) => Ok(ControlFlow::Break(())),
            Err(e) => Err(failure(e)),
        }
    }

    fn finish(mut self, send: &SyncSender<Message>) -> Result<u64, Failure> {
        let (encoder, next) = (&mut self.encoder, &mut self.clock);
        let (trim, trimmed) = (&mut self.trim, &mut self.trimmed);
        if let Some(r) = &mut self.resampler {
            r.finish(&mut |b| {
                let b = trim_block(b, trim, trimmed);
                encoder.push(&b, |frame| sent(send, next, frame))
            })
            .map_err(failure)?;
        }
        let next = &mut self.clock;
        match self.encoder.finish(|frame| sent(send, next, frame)) {
            Ok(summary) => Ok(summary.frames),
            Err(Error::Thread) => Ok(0),
            Err(e) => Err(failure(e)),
        }
    }
}

/// Sends a frame shown at `clock`'s next time, unless a later run starts after it, and moves
/// that time on a frame; [`Error::Thread`] when nobody listens any more.
fn sent(send: &SyncSender<Message>, clock: &mut Clock, data: &[u8]) -> Result<(), Error> {
    let samples = clock.next;
    clock.next += i64::from(FRAME);
    if clock
        .later_ns
        .is_some_and(|later| clock.setup.ns(samples) < later)
    {
        return Ok(());
    }
    let frame = AudioFrame {
        samples,
        placed: samples,
        lasts: i64::from(FRAME),
        data: data.to_vec(),
    };
    send.send(Message::Frame(frame)).map_err(|_| Error::Thread)
}

fn shape(audio: &Audio<'_>) -> (u8, u32) {
    match audio {
        Audio::Int(b) => (b.channels, b.sample_rate),
        Audio::Float(b) => (b.channels, b.sample_rate),
    }
}

/// `audio`'s channels as floats one after another, from sample `skip` of each on.
fn floats(audio: &Audio<'_>, skip: usize, out: &mut Vec<f32>) {
    out.clear();
    let (channels, _) = shape(audio);
    for c in 0..usize::from(channels) {
        match audio {
            Audio::Int(b) => {
                if let Some(samples) = b.channel_f32(c) {
                    out.extend(samples.skip(skip));
                }
            }
            Audio::Float(b) => {
                let channel = b.channel(c).unwrap_or_default();
                out.extend_from_slice(channel.get(skip..).unwrap_or_default());
            }
        }
    }
}

#[cfg(test)]
mod tests;
