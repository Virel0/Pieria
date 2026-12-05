//! Decoding AC-3 and E-AC-3 on several threads at once (`docs/decisions/threads.md`).
//!
//! A frame's blocks start afresh, and its dither starts from its own CRC words, so frames parse
//! independently; only the inverse transform chains them, each frame's first block adding the
//! second half of the previous frame's last transform. That half depends on that last block
//! alone, so a decoder that has just decoded the previous frame without an error holds exactly
//! the overlap any other decoder would after it, whatever came before. Workers therefore decode
//! a run of frames each, after decoding the frame before the run and throwing its audio away.
//!
//! The calling thread decides, as [`Threaded::decode`] stands in for [`Decoder::decode`]: it
//! finds the frames at the place it is asked to decode, and takes a worker's frame only if the
//! worker decoded the same bytes right after a frame the calling thread's last decode also
//! decoded without an error. Anything else it decodes itself, with its own decoder brought to
//! where its last decode left it, so frames, overlaps and errors are those of one thread.

use std::sync::Mutex;

use pieria_core::pipeline::{self, Feed};
use pieria_core::{Error, Threads};

use crate::decoder::{Decoder, FloatBlock, Frame, Options, Unit};
use crate::layout::Layout;

/// How many frames a worker decodes after the one it starts from: enough that decoding that one
/// again costs little, few enough that the frames waiting hold little memory.
const RUN: usize = 16;

/// The most bytes of frames in a run, past its last frame, so runs of E-AC-3 programmes of many
/// substreams stay small: 16 AC-3 frames at the highest bit rate fit.
const RUN_BYTES: usize = 64 * 1024;

/// The most spare sample buffers kept for the workers to decode into.
const SPARE: usize = 64;

/// Sample buffers of frames the calling thread is done with, for the workers to reuse.
#[derive(Default)]
struct Spare(Mutex<Vec<Vec<f32>>>);

impl Spare {
    fn take(&self) -> Vec<f32> {
        let mut kept = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.pop().unwrap_or_default()
    }

    fn give(&self, buffer: Vec<f32>) {
        let mut kept = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if kept.len() < SPARE {
            kept.push(buffer);
        }
    }
}

/// Decodes AC-3 or E-AC-3 with `options` on `threads` worker threads. `read` runs on a thread of
/// its own and hands over, in order, what the calling thread will decode: for each call, a place
/// that rises from call to call (a byte offset, or a packet's number and an offset in it) and
/// the bytes of the frames [`frame_len`](crate::frame_len) finds there. `take` runs on the
/// calling thread with a [`Threaded`] whose `decode` gives what [`Decoder::decode`] would, call
/// for call, taking frames decoded ahead where they match. Fails with [`Error::Thread`], without
/// calling `take`, if threads can't be started.
pub fn decode_threaded<R>(
    threads: Threads,
    options: Options,
    read: impl FnOnce(&mut dyn FnMut(u64, Vec<u8>) -> bool) -> Result<(), Error> + Send,
    take: impl FnOnce(&mut Threaded<'_>) -> R,
) -> Result<R, Error> {
    let spare = Spare::default();
    pipeline::ordered(
        threads,
        |feed| runs(feed, read),
        || Decoder::new(options),
        |decoder, run| decode_run(decoder, run, &spare),
        |results| {
            let mut threaded = Threaded {
                results,
                spare: &spare,
                run: Vec::new().into_iter(),
                current: None,
                decoder: Decoder::new(options),
                stale: Vec::new(),
                resync: false,
                last: Last::Nothing,
                done: false,
            };
            take(&mut threaded)
        },
    )
}

/// Frames for a worker: the frame before them to start from, if any, and each frame's place
/// and bytes; `first` counts the frames before them.
#[derive(Default)]
struct Run {
    before: Option<Vec<u8>>,
    first: u64,
    frames: Vec<(u64, Vec<u8>)>,
    bytes: usize,
}

/// Groups what `read` hands over into runs.
fn runs(
    feed: &mut Feed<'_, Run>,
    read: impl FnOnce(&mut dyn FnMut(u64, Vec<u8>) -> bool) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut run = Run::default();
    let mut count = 0u64;
    let result = read(&mut |place, bytes| {
        if run.frames.is_empty() {
            run.first = count;
        }
        run.bytes += bytes.len();
        run.frames.push((place, bytes));
        count += 1;
        if run.frames.len() < RUN && run.bytes < RUN_BYTES {
            return true;
        }
        let before = run.frames.last().map(|(_, b)| b.clone());
        let full = std::mem::replace(
            &mut run,
            Run {
                before,
                ..Run::default()
            },
        );
        feed.send(full)
    });
    if !run.frames.is_empty() {
        feed.send(run);
    }
    result
}

/// What a worker made of one frame: its place, its bytes, whether the worker decoded it right
/// after the frame before it decoded without an error (or at the start, from a new decoder), and
/// the frame if it decoded.
struct Ahead {
    place: u64,
    index: u64,
    bytes: Vec<u8>,
    after_good: bool,
    frame: Option<Owned>,
}

/// A decoded frame, owned.
struct Owned {
    samples: Vec<f32>,
    sample_rate: u32,
    channels: u8,
    len: usize,
    layout: Layout,
    locations: u16,
    dialnorm: u8,
    dialnorm2: Option<u8>,
    took: usize,
}

/// A worker: decodes a run's frames after the one before them.
fn decode_run(decoder: &mut Decoder, run: Run, spare: &Spare) -> std::vec::IntoIter<Ahead> {
    decoder.reset();
    // A new decoder is where the calling thread's starts.
    let mut good = run.first == 0;
    if let Some(before) = &run.before {
        good = decoder.decode(before).is_ok();
    }
    let mut done = Vec::with_capacity(run.frames.len());
    for (i, (place, bytes)) in run.frames.into_iter().enumerate() {
        let frame = own(decoder, &bytes, spare);
        done.push(Ahead {
            place,
            index: run.first + i as u64,
            bytes,
            after_good: good,
            frame: frame.ok(),
        });
        good = done.last().is_some_and(|a| a.frame.is_some());
    }
    done.into_iter()
}

/// Decodes `bytes`, keeping the frame.
fn own(decoder: &mut Decoder, bytes: &[u8], spare: &Spare) -> Result<Owned, Error> {
    let (frame, took) = decoder.decode(bytes)?;
    let mut owned = Owned {
        samples: spare.take(),
        sample_rate: frame.audio.sample_rate,
        channels: frame.audio.channels,
        len: frame.audio.len,
        layout: frame.layout,
        locations: frame.locations,
        dialnorm: frame.dialnorm,
        dialnorm2: frame.dialnorm2,
        took,
    };
    decoder.swap_samples(&mut owned.samples);
    owned
        .samples
        .truncate(owned.len * usize::from(owned.channels));
    Ok(owned)
}

/// The decode the calling thread last made that changed its decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Last {
    /// None yet: the decoder is new.
    Nothing,
    /// The frame the reading thread handed over `index`-th, decoded without an error.
    Good(u64),
    /// Anything else: an error partway, or frames the reading thread didn't hand over.
    Other,
}

/// The calling thread's decoder in [`decode_threaded`]: [`Threaded::decode`] gives what
/// [`Decoder::decode`] would, taking frames decoded ahead where they are exactly what it would
/// decode.
pub struct Threaded<'a> {
    results: &'a mut dyn Iterator<Item = Result<std::vec::IntoIter<Ahead>, Error>>,
    spare: &'a Spare,
    /// The frames of the run being taken that the calling thread hasn't reached.
    run: std::vec::IntoIter<Ahead>,
    /// The frame decoded ahead that the calling thread has reached or not yet reached.
    current: Option<Ahead>,
    /// The calling thread's own decoder, and the frame it must decode to catch up with frames
    /// taken from workers, if `resync`.
    decoder: Decoder,
    stale: Vec<u8>,
    resync: bool,
    last: Last,
    /// Whether the runs have ended, or a thread failed: the rest is decoded here.
    done: bool,
}

impl Threaded<'_> {
    /// Decodes the sync frame `data` starts with, at `place`, and for E-AC-3 the substreams that
    /// go with it, as [`Decoder::decode`] does: the same frame, bytes taken and errors, call for
    /// call. Places must rise from call to call, as the reading thread's do; a call may come
    /// again at the same place, with more data, after [`Error::Truncated`].
    pub fn decode(&mut self, place: u64, data: &[u8]) -> Result<(Frame<'_>, usize), Error> {
        // Finding the frames changes nothing in a decoder, so an error here leaves `last` be.
        let unit = Unit::find(data)?;
        let bytes = data.get(..unit.len).unwrap_or_default();
        let last = self.last;
        let (take, index) = match self.reach(place) {
            Some(ahead) if ahead.bytes == bytes => {
                let follows = match last {
                    Last::Nothing => ahead.index == 0,
                    Last::Good(i) => ahead.index == i.wrapping_add(1),
                    Last::Other => false,
                };
                let take = follows && ahead.after_good && ahead.frame.is_some();
                (take, Some(ahead.index))
            }
            _ => (false, None),
        };
        if take {
            self.last = index.map_or(Last::Other, Last::Good);
            // The calling thread's decoder must decode this frame before it decodes another.
            self.stale.clear();
            self.stale.extend_from_slice(bytes);
            self.resync = true;
            let owned = self.current.as_ref().and_then(|a| a.frame.as_ref());
            return owned.map(|o| (o.frame(), o.took)).ok_or(Error::Thread);
        }
        if self.resync {
            self.resync = false;
            // It decoded without an error before, and decodes the same way again.
            let _ = self.decoder.decode(&self.stale);
        }
        let result = self.decoder.decode_found(data, &unit);
        self.last = match (&result, index) {
            (Ok(_), Some(i)) => Last::Good(i),
            _ => Last::Other,
        };
        result
    }

    /// The frame decoded ahead at `place`, after passing those before it, if there is one.
    fn reach(&mut self, place: u64) -> Option<&Ahead> {
        loop {
            match &self.current {
                Some(ahead) if ahead.place >= place => break,
                Some(_) => {
                    if let Some(owned) = self.current.take().and_then(|a| a.frame) {
                        self.spare.give(owned.samples);
                    }
                }
                None if self.done => return None,
                None => {
                    self.current = self.run.next();
                    if self.current.is_none() {
                        match self.results.next() {
                            Some(Ok(run)) => self.run = run,
                            // The reading thread's errors are the caller's to meet itself.
                            Some(Err(_)) | None => self.done = true,
                        }
                    }
                }
            }
        }
        self.current.as_ref().filter(|a| a.place == place)
    }
}

impl Owned {
    /// The frame, borrowing its samples.
    fn frame(&self) -> Frame<'_> {
        Frame {
            audio: FloatBlock {
                sample_rate: self.sample_rate,
                channels: self.channels,
                len: self.len,
                samples: &self.samples,
            },
            layout: self.layout,
            locations: self.locations,
            dialnorm: self.dialnorm,
            dialnorm2: self.dialnorm2,
        }
    }
}

#[cfg(test)]
mod tests;
