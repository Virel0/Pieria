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

/// The most spare sample buffers kept for the workers to decode into.
const SPARE: usize = 64;

/// A frame's samples, or why it didn't decode.
type Done = Result<Owned, Error>;

/// A decoded frame's samples, planar, and its length.
struct Owned {
    samples: Vec<i32>,
    len: usize,
}

/// Sample buffers of frames the calling thread is done with, for the workers to reuse.
#[derive(Default)]
struct Spare(Mutex<Vec<Vec<i32>>>);

impl Spare {
    fn take(&self) -> Vec<i32> {
        let mut kept = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.pop().unwrap_or_default()
    }

    fn give(&self, buffer: Vec<i32>) {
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
    let spare = Spare::default();
    pipeline::ordered(
        threads,
        |feed| runs(feed, read),
        || Decoder::new(config, limits),
        |decoder, run| decode_run(decoder, run, &spare),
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
    spare: &Spare,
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

/// Groups what `read` hands over into runs of frames.
fn runs(
    feed: &mut Feed<'_, Vec<Vec<u8>>>,
    read: impl FnOnce(&mut dyn FnMut(Vec<u8>) -> bool) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut run = Vec::with_capacity(RUN);
    let result = read(&mut |bytes| {
        run.push(bytes);
        run.len() < RUN || feed.send(std::mem::replace(&mut run, Vec::with_capacity(RUN)))
    });
    // What was read before an error is handed on first, as one thread would have decoded it
    // before meeting the error.
    if !run.is_empty() {
        feed.send(run);
    }
    result
}

/// A worker: decodes a run's frames, each as [`Decoder::decode`] does.
fn decode_run(decoder: &mut Decoder, run: Vec<Vec<u8>>, spare: &Spare) -> Vec<Done> {
    run.iter()
        .map(|bytes| {
            let len = decoder.decode(bytes)?.len;
            let mut samples = spare.take();
            decoder.swap_samples(&mut samples);
            samples.truncate(len * usize::from(decoder.config().channels));
            Ok(Owned { samples, len })
        })
        .collect()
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
