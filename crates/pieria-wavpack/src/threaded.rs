//! Decoding a WavPack file's frames on several threads at once (`docs/decisions/threads.md`).
//! Every block starts afresh, its passes, weights, samples and medians all in its own
//! sub-blocks, so frames decode independently: a reading thread groups the file's blocks into
//! frames and runs of frames, workers decode the runs, and the calling thread hands the frames
//! on in order, as [`each_frame`](crate::each_frame) would. A hybrid block in hybrid mode
//! starts afresh too: its error limits, and its correction block's noise shaping, have their
//! own sub-blocks.

use std::ops::ControlFlow;

use pieria_core::pipeline::{self, Feed};
use pieria_core::{Error, Limits, Source, Threads};

use crate::decoder::{Block, Decoder, FloatBlock, Frame, Samples};
use crate::file::{Corrections, Tally, each_frame_corrected, walk};
use crate::header::Header;

/// How many frames a worker decodes at a time: enough to keep it busy, few enough that the
/// frames waiting hold little memory.
const RUN: usize = 8;

/// A frame's blocks, as read, each with its correction block where there is one.
type Blocks = Vec<(Header, Vec<u8>, Option<(Header, Vec<u8>)>)>;

/// A decoded frame, owned, with its block's error where it didn't decode.
enum Done {
    Int(OwnedBlock<i32>, u8, u32),
    Float(OwnedBlock<f32>, u32),
    Failed(Error),
}

/// A frame's samples and shape.
struct OwnedBlock<T> {
    sample_rate: u32,
    channels: u8,
    len: usize,
    samples: Vec<T>,
}

/// [`each_frame`], decoding on `threads` worker threads; with one thread, or if threads can't
/// be started, on the calling thread.
pub fn each_frame_threaded<S: Source + Sync + ?Sized>(
    source: &S,
    limits: &Limits,
    threads: Threads,
    each: impl FnMut(&Frame<'_>) -> Result<ControlFlow<()>, Error>,
) -> Result<u64, Error> {
    each_frame_threaded_corrected(source, None, limits, threads, each)
}

/// [`each_frame_corrected`](crate::each_frame_corrected), decoding on `threads` worker threads
/// as [`each_frame_threaded`] does.
pub fn each_frame_threaded_corrected<S: Source + Sync + ?Sized>(
    source: &S,
    correction: Option<&(dyn Source + Sync)>,
    limits: &Limits,
    threads: Threads,
    mut each: impl FnMut(&Frame<'_>) -> Result<ControlFlow<()>, Error>,
) -> Result<u64, Error> {
    if threads.get() > 1 {
        let ran = pipeline::ordered(
            threads,
            |feed| read(source, correction, limits, feed),
            || Decoder::new(*limits),
            decode,
            |results| {
                let mut tally = Tally::default();
                for run in results {
                    for done in run? {
                        if hand_on(done, &mut tally, &mut each)?.is_break() {
                            return tally.verdict();
                        }
                    }
                }
                tally.verdict()
            },
        );
        if let Ok(decoded) = ran {
            return decoded;
        }
    }
    each_frame_corrected(source, correction, limits, each)
}

/// Groups the file's blocks into frames, a frame from a block flagged initial to one flagged
/// final, and hands runs of them on.
fn read<S: Source + ?Sized>(
    source: &S,
    correction: Option<&(dyn Source + Sync)>,
    limits: &Limits,
    feed: &mut Feed<'_, Vec<Blocks>>,
) -> Result<(), Error> {
    let mut run: Vec<Blocks> = Vec::with_capacity(RUN);
    let mut frame: Blocks = Vec::new();
    let mut corrections = correction.map(|c| Corrections::new(c, limits));
    let walked = walk(source, limits, |header, body| {
        if header.samples == 0 {
            return Ok(ControlFlow::Continue(()));
        }
        let paired = match corrections.as_mut() {
            Some(c) => c.paired(header)?.map(|(h, b)| (h, b.to_vec())),
            None => None,
        };
        // A frame broken off by the next one's start goes to a worker too, which fails it as
        // the calling thread's decoder would.
        if header.initial() && !frame.is_empty() {
            run.push(std::mem::take(&mut frame));
        }
        frame.push((*header, body.to_vec(), paired));
        if header.last() {
            run.push(std::mem::take(&mut frame));
        }
        if run.len() >= RUN && !feed.send(std::mem::replace(&mut run, Vec::with_capacity(RUN))) {
            return Ok(ControlFlow::Break(()));
        }
        Ok(ControlFlow::Continue(()))
    });
    // What was read before an error is handed on first, as the calling thread would have
    // decoded it before meeting the error.
    if !frame.is_empty() {
        run.push(frame);
    }
    if !run.is_empty() {
        feed.send(run);
    }
    walked
}

/// Decodes a run of frames, every block of them, as the calling thread would: a block that
/// fails doesn't stop the blocks after it, as one of them may fail in a way that ends the file.
fn decode(decoder: &mut Decoder, run: Vec<Blocks>) -> Vec<Done> {
    run.iter()
        .flatten()
        .filter_map(|(header, body, correction)| {
            let correction = correction.as_ref().map(|(h, b)| (*h, b.as_slice()));
            match decoder.block_corrected(header, body, correction) {
                Ok(Some(frame)) => Some(owned(&frame)),
                Ok(None) => None,
                Err(e) => Some(Done::Failed(e)),
            }
        })
        .collect()
}

fn owned(frame: &Frame<'_>) -> Done {
    match frame.samples {
        Samples::Int(b) => Done::Int(
            OwnedBlock {
                sample_rate: b.sample_rate,
                channels: b.channels,
                len: b.len,
                samples: b.samples.to_vec(),
            },
            b.bits_per_sample,
            frame.mask,
        ),
        Samples::Float(b) => Done::Float(
            OwnedBlock {
                sample_rate: b.sample_rate,
                channels: b.channels,
                len: b.len,
                samples: b.samples.to_vec(),
            },
            frame.mask,
        ),
    }
}

/// Hands a decoded frame on, or keeps its error as [`each_frame`] does.
fn hand_on(
    done: Done,
    tally: &mut Tally,
    each: &mut impl FnMut(&Frame<'_>) -> Result<ControlFlow<()>, Error>,
) -> Result<ControlFlow<()>, Error> {
    match done {
        Done::Int(b, bits_per_sample, mask) => {
            let frame = Frame {
                samples: Samples::Int(Block {
                    sample_rate: b.sample_rate,
                    bits_per_sample,
                    channels: b.channels,
                    len: b.len,
                    samples: &b.samples,
                }),
                mask,
            };
            tally.frame(Ok(Some(frame)), each)
        }
        Done::Float(b, mask) => {
            let frame = Frame {
                samples: Samples::Float(FloatBlock {
                    sample_rate: b.sample_rate,
                    channels: b.channels,
                    len: b.len,
                    samples: &b.samples,
                }),
                mask,
            };
            tally.frame(Ok(Some(frame)), each)
        }
        Done::Failed(e) => tally.frame(Err(e), each),
    }
}
