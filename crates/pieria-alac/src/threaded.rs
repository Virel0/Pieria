//! Decoding ALAC frames on several threads at once (`docs/decisions/threads.md`). A frame holds
//! everything it needs, its predictors, coefficients and mixing all in its own elements, so
//! frames decode independently: a reading thread hands frames over in order, workers decode
//! runs of them, and the calling thread takes each frame's result in order, exactly what
//! [`Decoder::decode`] gives for it.

use std::ops::ControlFlow;
use std::sync::Mutex;

use pieria_core::pipeline::{self, Feed};
use pieria_core::{Error, Limits, Threads};

use crate::config::Config;
use crate::decoder::{Block, Decoder};

/// How many frames a worker decodes at a time: enough to keep it busy, few enough that the
/// frames waiting hold little memory.
const RUN: usize = 8;

/// The most spare buffers of each kind kept for reuse.
const SPARE: usize = 64;

/// A frame's samples, or why it didn't decode.
type Done = Result<Owned, Error>;

/// A decoded frame's samples, planar, and its length.
struct Owned {
    samples: Vec<i32>,
    len: usize,
}

/// A run of frames' bytes, one after another, and where each ends. The reading thread copies
/// each frame in and frees the frame's own buffer there: buffers allocated on one thread and
/// freed on another made musl's allocator map and unmap memory for nearly every frame, and
/// each unmapping interrupts every thread of the job to flush its address translations.
#[derive(Default)]
struct Run {
    bytes: Vec<u8>,
    ends: Vec<usize>,
}

impl Run {
    fn push(&mut self, frame: &[u8]) {
        self.bytes.extend_from_slice(frame);
        self.ends.push(self.bytes.len());
    }

    /// The frames' bytes, in order.
    fn frames(&self) -> impl Iterator<Item = &[u8]> {
        let starts = std::iter::once(0).chain(self.ends.iter().copied());
        starts
            .zip(&self.ends)
            .map(|(start, &end)| self.bytes.get(start..end).unwrap_or_default())
    }

    fn clear(&mut self) {
        self.bytes.clear();
        self.ends.clear();
    }
}

/// Buffers the calling thread or the workers are done with, for reuse: frames' samples, and
/// runs' bytes.
struct Spare<T>(Mutex<Vec<T>>);

impl<T: Default> Spare<T> {
    fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn take(&self) -> T {
        let mut kept = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.pop().unwrap_or_default()
    }

    fn give(&self, buffer: T) {
        let mut kept = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if kept.len() < SPARE {
            kept.push(buffer);
        }
    }
}

/// Decodes the ALAC frames of the stream `config` describes, within `limits`, on `threads`
/// worker threads. `read` runs on a thread of its own and hands over each frame's bytes in
/// order, stopping when its callback says false. `each` runs on the calling thread with what
/// [`Decoder::decode`] gives for each frame, in order, and says whether to go on.
///
/// The first error `each` returns, or else `read`'s, ends the decoding and is returned, after
/// every frame `read` handed over before it reached `each`. With one thread, `read` and the
/// decoding run on the calling thread. Fails with [`Error::Thread`], before `each` sees a frame,
/// if threads can't be started.
pub fn decode_threaded(
    threads: Threads,
    config: Config,
    limits: Limits,
    read: impl FnOnce(&mut dyn FnMut(Vec<u8>) -> bool) -> Result<(), Error> + Send,
    mut each: impl FnMut(Result<Block<'_>, Error>) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    if threads.get() == 1 {
        return one_thread(config, limits, read, each);
    }
    let spare = Spare::new();
    let spare_runs = Spare::new();
    pipeline::ordered(
        threads,
        |feed| runs(feed, read, &spare_runs),
        || Decoder::new(config, limits),
        |decoder, run| decode_run(decoder, run, &spare, &spare_runs),
        |results| {
            for run in results {
                for done in run? {
                    if hand_on(done, &config, &spare, &mut each)?.is_break() {
                        return Ok(());
                    }
                }
            }
            Ok(())
        },
    )?
}

/// Hands a frame's result to `each`, and its samples' buffer back for reuse.
fn hand_on(
    done: Done,
    config: &Config,
    spare: &Spare<Vec<i32>>,
    each: &mut impl FnMut(Result<Block<'_>, Error>) -> Result<ControlFlow<()>, Error>,
) -> Result<ControlFlow<()>, Error> {
    match done {
        Ok(owned) => {
            let flow = each(Ok(block(config, &owned)));
            spare.give(owned.samples);
            flow
        }
        Err(e) => each(Err(e)),
    }
}

/// [`decode_threaded`] on the calling thread alone.
fn one_thread(
    config: Config,
    limits: Limits,
    read: impl FnOnce(&mut dyn FnMut(Vec<u8>) -> bool) -> Result<(), Error>,
    mut each: impl FnMut(Result<Block<'_>, Error>) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let mut decoder = Decoder::new(config, limits);
    let mut failed = None;
    let read = read(&mut |bytes| match each(decoder.decode(&bytes)) {
        Ok(flow) => flow.is_continue(),
        Err(e) => {
            failed = Some(e);
            false
        }
    });
    failed.map_or(read, Err)
}

/// Groups what `read` hands over into runs of frames, in buffers from `spare`. Each frame's own
/// buffer is freed, or kept by [`pieria_core::buffers`] if large, on this thread.
fn runs(
    feed: &mut Feed<'_, Run>,
    read: impl FnOnce(&mut dyn FnMut(Vec<u8>) -> bool) -> Result<(), Error>,
    spare: &Spare<Run>,
) -> Result<(), Error> {
    let mut run = spare.take();
    let result = read(&mut |bytes| {
        run.push(&bytes);
        pieria_core::buffers::give(bytes);
        run.ends.len() < RUN || feed.send(std::mem::replace(&mut run, spare.take()))
    });
    // What was read before an error is handed on first, as one thread would have decoded it
    // before meeting the error.
    if !run.ends.is_empty() {
        feed.send(run);
    }
    result
}

/// A worker: decodes a run's frames, each as [`Decoder::decode`] does, and hands the run's
/// buffer back.
fn decode_run(
    decoder: &mut Decoder,
    mut run: Run,
    spare: &Spare<Vec<i32>>,
    spare_runs: &Spare<Run>,
) -> Vec<Done> {
    let done = run
        .frames()
        .map(|bytes| {
            let len = decoder.decode(bytes)?.len;
            let mut samples = spare.take();
            decoder.swap_samples(&mut samples);
            samples.truncate(len * usize::from(decoder.config().channels));
            Ok(Owned { samples, len })
        })
        .collect();
    run.clear();
    spare_runs.give(run);
    done
}

/// The frame `owned` holds, as [`Decoder::decode`] gave it.
fn block<'a>(config: &Config, owned: &'a Owned) -> Block<'a> {
    Block {
        sample_rate: config.sample_rate,
        bits_per_sample: config.bit_depth,
        channels: config.channels,
        len: owned.len,
        samples: &owned.samples,
    }
}
