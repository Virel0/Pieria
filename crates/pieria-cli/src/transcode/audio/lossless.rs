//! `--audio-codec flac` and `alac`: the stream decoded, cut, folded down and compressed as for
//! AAC, then encoded without loss as `pieria convert` encodes it, in frames of 4,096 samples, as
//! Melete asks ffmpeg for: integers of up to 16 bits as 16, wider ones and floats as 24 (ALAC
//! keeps 32-bit integers whole), at the source's rate.
//!
//! Frame k holds the samples from `k × 4,096` after the first segment's start. A run from a later
//! segment starts on that grid, and a frame depends on nothing but its samples and, in FLAC, its
//! number, so its frames are the full run's byte for byte. It starts reading near its segment where
//! the source and its container allow it (`lossless/near.rs`). Where the audio is compressed, whose
//! gain follows what came before, the compressor gets a run-in as AAC's encoder does
//! ([`super::start::RUN_IN`]).
//!
//! One thread decodes the stream and gathers the frames' samples, [`WORKERS`] encode a frame
//! each, and the calling thread sends the frames on in order. A frame depends on no other, so
//! they are the ones a single thread makes.

use std::ffi::OsString;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::mpsc::SyncSender;

use pieria_audio::Audio;
use pieria_core::{Error, Threads, pipeline};
use pieria_downmix::Levels;
use pieria_fmp4::{SampleEntry, TrackSetup};
use pieria_remux::Carried;

use super::super::hls::ticks;
use super::start::RUN_IN;
use super::{
    AudioFrame, AudioSetup, Become, Described, Kept, Message, Run, Wanted, decoded, shape,
};
use crate::convert::compressing::Compressing;
use crate::convert::mixing::{self, Mixing};
use crate::convert::samples::{Shape, convert};
use crate::{Failure, failure};

mod frames;
mod near;

use frames::{Encoder, Samples, encode_frame};
use near::Near;

/// The samples a frame holds.
pub(super) const FRAME: u32 = 4096;

/// The threads that encode. Encoding six channels takes up to twice as long as decoding them
/// from TrueHD, so two keep up with the decoder.
const WORKERS: usize = 2;

/// Decodes the stream and encodes `run`'s frames, sending the setup and each frame on `send`.
pub(super) fn encode(
    name: &OsString,
    wanted: &Wanted,
    (run, zero_ns): (Run, i64),
    send: &SyncSender<Message>,
) -> Result<(), Failure> {
    let near = match run.later_ns {
        Some(_) => Near::find(name, wanted, (run, zero_ns))?,
        None => None,
    };
    encode_blocks(wanted, (run, zero_ns), send, |block| {
        // Where nothing near the segment decodes in time, from the start.
        if let Some(near) = &near
            && near.decoded(name, wanted.stream, block)?
        {
            return Ok(());
        }
        decoded(name, wanted.stream, &mut |audio, speakers| {
            block(audio, speakers, None)
        })
    })
}

/// What takes decoded blocks: each with the speakers its channels feed and, where decoding didn't
/// start with the stream, its first sample's number in it.
type Take<'a> = dyn FnMut(&Audio<'_>, &[u32], Option<u64>) -> Result<ControlFlow<()>, Failure> + 'a;

/// Encodes the blocks `read` hands on, as [`encode`] says.
fn encode_blocks(
    wanted: &Wanted,
    (run, zero_ns): (Run, i64),
    send: &SyncSender<Message>,
    read: impl FnOnce(&mut Take<'_>) -> Result<(), Failure> + Send,
) -> Result<(), Failure> {
    let mut refused: Option<Failure> = None;
    let gather = |feed: &mut pipeline::Feed<'_, Samples>| {
        let mut job = Job::new(wanted, (run, zero_ns));
        let mut out = |samples| feed.send(samples);
        let read = read(&mut |audio, speakers, at| {
            job.resume(at);
            job.block(audio, speakers, (send, &mut out))
        });
        read.and_then(|()| job.finish(&mut out)).map_err(|f| {
            refused = Some(f);
            Error::Thread
        })
    };
    let encoded = pipeline::ordered(
        Threads::new(WORKERS),
        gather,
        || None,
        encode_frame,
        |frames| {
            for frame in frames {
                // Nobody listening any more: the transcode stopped.
                if send.send(Message::Frame(frame??)).is_err() {
                    break;
                }
            }
            Ok(())
        },
    );
    // What reading refused comes first: here it only shows as a thread that stopped.
    match (refused, encoded) {
        (Some(f), _) => Err(f),
        (None, encoded) => encoded.and_then(|sent| sent).map_err(failure),
    }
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

/// The samples a later run compresses and leaves out before its first frame.
fn run_in(wanted: &Wanted) -> u64 {
    match wanted.compress {
        Some(_) => RUN_IN * u64::from(super::FRAME),
        None => 0,
    }
}

/// The conversion under way.
pub(super) struct Job<'w> {
    wanted: &'w Wanted,
    run: Run,
    zero_ns: i64,
    start: Option<Start>,
    /// Samples decoded so far, or passed over before the first one decoded.
    seen: u64,
    /// Whether samples were kept yet.
    taking: bool,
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

/// The frame being gathered, once the first block has given the stream's shape.
struct Started {
    codec: Become,
    shape: Shape,
    setup: AudioSetup,
    /// The frame's number, and when it's shown, in samples.
    number: u64,
    next: i64,
    later_ns: Option<i64>,
    /// Its samples so far, each channel's from a multiple of [`FRAME`].
    gathered: Vec<i32>,
    held: usize,
}

/// Where a frame's samples go; false once nobody takes them.
type Out<'a> = dyn FnMut(Samples) -> bool + 'a;

impl<'w> Job<'w> {
    pub(super) fn new(wanted: &'w Wanted, (run, zero_ns): (Run, i64)) -> Self {
        Self {
            wanted,
            run,
            zero_ns,
            start: None,
            seen: 0,
            taking: false,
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

    /// Says that the next block starts at sample `at` of the stream, where that's known: each
    /// says it better than the one before (`pieria_audio::each_block_from`), so it counts until
    /// samples are kept, which then follow on from each other.
    fn resume(&mut self, at: Option<u64>) {
        if let Some(at) = at.filter(|_| !self.taking) {
            self.seen = at;
        }
    }

    /// Takes one decoded block: drops what comes before the cut, folds and compresses the rest,
    /// sends the setup on `send` once it's known, and hands the frames it completes to `out`.
    /// Breaks off when nobody listens any more.
    fn block(
        &mut self,
        audio: &Audio<'_>,
        speakers: &[u32],
        (send, out): (&SyncSender<Message>, &mut Out<'_>),
    ) -> Result<ControlFlow<()>, Failure> {
        let (channels, rate) = shape(audio);
        if *self.source.get_or_insert((channels, rate)) != (channels, rate) {
            return Err(changed());
        }
        let start = match self.start {
            Some(start) => start,
            None => {
                let start = Start::of(self.run, self.zero_ns, (rate, run_in(self.wanted)));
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
        self.taking |= skip < len;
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
        started.push(&audio, speakers, (&mut self.planar, out))
    }

    /// Hands the last frame's samples on.
    fn finish(self, out: &mut Out<'_>) -> Result<(), Failure> {
        let mut started = self
            .started
            .ok_or_else(|| Failure::new(4, "an audio stream with nothing after the start"))?;
        if started.held > 0 {
            started.hand_on(out);
        }
        Ok(())
    }
}

impl Started {
    /// Gathers frames of `codec` from blocks like `audio`, whose channels feed `speakers`, the
    /// first where `start` says, those shown before `later_ns` left out.
    fn new(
        codec: Become,
        audio: &Audio<'_>,
        speakers: &[u32],
        (start, later_ns): (Start, Option<i64>),
    ) -> Result<Self, Failure> {
        let shape = shape_of(codec, audio, speakers)?;
        let (rate, channels, depth) = (shape.sample_rate, shape.channels, shape.depth);
        let encoder = Encoder::new(codec, &shape).map_err(failure)?;
        let described = encoder.described().map_err(failure)?;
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
            codec,
            shape,
            setup,
            number: start.frame,
            next: start.shown,
            later_ns,
            gathered: vec![0; FRAME as usize * usize::from(channels)],
            held: 0,
        })
    }

    /// Gathers `audio`, converted into `planar`, handing on the frames it completes.
    fn push(
        &mut self,
        audio: &Audio<'_>,
        speakers: &[u32],
        (planar, out): (&mut Vec<i32>, &mut Out<'_>),
    ) -> Result<ControlFlow<()>, Failure> {
        if shape_of(self.codec, audio, speakers)? != self.shape {
            return Err(changed());
        }
        convert(audio, &self.shape, planar);
        let (size, len) = (FRAME as usize, audio.len());
        let mut done = 0;
        while done < len {
            let take = (size - self.held).min(len - done);
            for c in 0..usize::from(self.shape.channels) {
                let from = planar.get(c * len + done..c * len + done + take);
                let at = c * size + self.held;
                if let (Some(from), Some(to)) = (from, self.gathered.get_mut(at..at + take)) {
                    to.copy_from_slice(from);
                }
            }
            self.held += take;
            done += take;
            if self.held == size && !self.hand_on(out) {
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Hands the samples held on to `out` as a frame, unless a later run starts after it; false
    /// when nobody takes them any more.
    fn hand_on(&mut self, out: &mut Out<'_>) -> bool {
        let (size, len) = (FRAME as usize, std::mem::take(&mut self.held));
        let (number, shown) = (self.number, self.next);
        self.number += 1;
        self.next += i64::try_from(len).unwrap_or(0);
        if self.later_ns.is_some_and(|at| !self.setup.after(shown, at)) {
            return true;
        }
        let channels = self.gathered.chunks_exact(size);
        let planar = channels.flat_map(|c| c.get(..len).unwrap_or_default());
        out(Samples {
            codec: self.codec,
            shape: self.shape.clone(),
            number,
            shown,
            planar: planar.copied().collect(),
            len,
        })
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

#[cfg(test)]
mod tests;
