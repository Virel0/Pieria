//! Decoding a track on several threads (`docs/decisions/threads.md`): its packets read on a
//! thread of their own, and a multistream track's streams decoded side by side.
//!
//! A track's streams are independent decoders, each fed its own part of every packet, so each
//! can run on a thread of its own. The calling thread splits each packet into its streams'
//! parts, as one thread would, and hands batches of packets to the workers, each of which
//! decodes the parts of the streams it holds, in order. The calling thread then takes the
//! workers' blocks and puts each packet together as [`StreamDecoder::decode`] does, errors
//! included: a packet that doesn't split is an error no stream decodes, and a stream that fails
//! to decode its part gives the first error in stream order, after every stream has decoded
//! its own. So every thread count gives the same blocks and errors, in the same order.

use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;

use pieria_core::pipeline::{self, Batch, Drain};
use pieria_core::{Error, Threads};

use super::{Output, StreamDecoder, split};
use crate::decoder::{Decoder, FloatBlock, SAMPLE_RATE};
use crate::packet::Packet;

/// Packets in a batch for the stream workers: enough that waking a worker costs little beside
/// decoding them, few enough that the samples waiting stay small (16 packets of 20 ms in 5.1
/// are under 400 KiB).
const PACKETS: usize = 16;

/// How the reading thread hands packets over: a few dozen at a time.
const READING: Batch<Vec<u8>> = Batch {
    items: 32,
    bytes: 256 * 1024,
    weigh: Vec::len,
};

/// A batch of packets for the stream workers: each packet's bytes and, for a packet that
/// splits, where each stream's part starts.
struct Job {
    packets: Vec<Vec<u8>>,
    starts: Vec<Option<Vec<usize>>>,
}

/// What a worker made of a batch: for each packet in turn and each of its streams in turn,
/// where the block's planar samples start in `samples` and its samples per channel, or the
/// error. A packet that didn't split has no entries.
#[derive(Default)]
struct Done {
    blocks: Vec<Result<(usize, usize), Error>>,
    samples: Vec<f32>,
}

/// The calling thread's end of a worker: its jobs, its results, and spent results going back
/// for reuse.
struct Link {
    jobs: SyncSender<Arc<Job>>,
    done: Receiver<Done>,
    back: SyncSender<Done>,
}

impl StreamDecoder {
    /// Decodes the packets `read` hands over, in order, giving each one's result to `each` as
    /// [`StreamDecoder::decode`] would give it, until `each` breaks. `read` hands each packet
    /// to the function it is given, which says false once decoding has stopped.
    ///
    /// With more than one thread, `read` runs on a thread of its own, and a track of several
    /// streams decodes them on up to `threads` threads at once; with one, everything runs on
    /// the calling thread. Every count gives the same results. Gives the reading's error, after
    /// the packets read before it, or [`Error::Thread`] if a thread couldn't be started. After
    /// `each` breaks, the streams may have decoded packets past the last one it was given, so a
    /// decoder used again should be [reset](StreamDecoder::reset) first.
    pub fn decode_threaded(
        &mut self,
        threads: Threads,
        read: impl FnOnce(&mut dyn FnMut(Vec<u8>) -> bool) -> Result<(), Error> + Send,
        mut each: impl FnMut(Result<FloatBlock<'_>, Error>) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        if threads.get() == 1 {
            return read(&mut |packet| each(self.decode(&packet)).is_continue());
        }
        let workers = threads.get().min(self.streams.len());
        let read = move |feed: &mut pipeline::Feed<'_, Vec<u8>>| read(&mut |p| feed.send(p));
        pipeline::read_ahead(READING, read, |drain| {
            if workers < 2 {
                return inline(self, drain, &mut each);
            }
            let StreamDecoder { streams, out } = self;
            side_by_side(streams, out, workers, drain, &mut each)
        })?
    }
}

/// Decodes every packet `drain` gives on the calling thread.
fn inline(
    decoder: &mut StreamDecoder,
    drain: &mut Drain<Vec<u8>>,
    each: &mut impl FnMut(Result<FloatBlock<'_>, Error>) -> ControlFlow<()>,
) -> Result<(), Error> {
    for packet in drain {
        if each(decoder.decode(&packet?)).is_break() {
            break;
        }
    }
    Ok(())
}

/// Shares `count` streams, the first `coupled` stereo, between `workers` groups, each stream to
/// the group with the least work so far: a stereo stream counts as one and a half mono ones.
fn assign(count: usize, coupled: usize, workers: usize) -> Vec<Vec<usize>> {
    let mut groups = vec![Vec::new(); workers.max(1)];
    let mut load = vec![0usize; groups.len()];
    for s in 0..count {
        let lightest = (0..load.len()).min_by_key(|&w| load.get(w)).unwrap_or(0);
        if let (Some(group), Some(l)) = (groups.get_mut(lightest), load.get_mut(lightest)) {
            group.push(s);
            *l += if s < coupled { 3 } else { 2 };
        }
    }
    groups
}

/// Decodes the packets `drain` gives with the streams shared between `workers` threads, the
/// calling thread putting each packet together from their blocks.
fn side_by_side(
    streams: &mut [Decoder],
    out: &mut Output,
    workers: usize,
    drain: &mut Drain<Vec<u8>>,
    each: &mut impl FnMut(Result<FloatBlock<'_>, Error>) -> ControlFlow<()>,
) -> Result<(), Error> {
    let count = streams.len();
    let groups = assign(count, out.coupled, workers);
    // Where each stream's blocks are: its worker, and its place in the worker's group.
    let mut places = vec![(0, 0); count];
    for (w, group) in groups.iter().enumerate() {
        for (i, &s) in group.iter().enumerate() {
            if let Some(p) = places.get_mut(s) {
                *p = (w, i);
            }
        }
    }
    let mut decoders: Vec<Option<&mut Decoder>> = streams.iter_mut().map(Some).collect();
    let owned: Vec<Vec<(usize, &mut Decoder)>> = groups
        .iter()
        .map(|group| {
            let mut take = |s: usize| Some((s, decoders.get_mut(s)?.take()?));
            group.iter().filter_map(|&s| take(s)).collect()
        })
        .collect();
    let sizes: Vec<usize> = owned.iter().map(Vec::len).collect();
    thread::scope(|scope| {
        let mut links = Vec::with_capacity(owned.len());
        for group in owned {
            links.push(start(scope, group, count)?);
        }
        let layout = Layout {
            places: &places,
            sizes: &sizes,
        };
        run(&links, layout, out, drain, each)
    })
}

/// Starts a worker on `group`, the streams it decodes, of `count`.
fn start<'scope>(
    scope: &'scope thread::Scope<'scope, '_>,
    mut group: Vec<(usize, &'scope mut Decoder)>,
    count: usize,
) -> Result<Link, Error> {
    let (jobs, job_queue) = mpsc::sync_channel::<Arc<Job>>(2);
    let (done_tx, done) = mpsc::sync_channel::<Done>(2);
    let (back, spent) = mpsc::sync_channel::<Done>(2);
    thread::Builder::new()
        .spawn_scoped(scope, move || {
            for job in job_queue {
                let mut done = spent.try_recv().unwrap_or_default();
                work(&mut group, count, &job, &mut done);
                if done_tx.send(done).is_err() {
                    break;
                }
            }
        })
        .map_err(|_| Error::Thread)?;
    Ok(Link { jobs, done, back })
}

/// Decodes the parts of `group`'s streams, of `count`, of every packet of `job` that splits.
fn work(group: &mut [(usize, &mut Decoder)], count: usize, job: &Job, done: &mut Done) {
    done.blocks.clear();
    done.samples.clear();
    for (packet, starts) in job.packets.iter().zip(&job.starts) {
        let Some(starts) = starts else {
            continue;
        };
        for (s, decoder) in group.iter_mut() {
            let at = starts.get(*s).copied().unwrap_or(0);
            let rest = packet.get(at..).unwrap_or_default();
            let block = Packet::parse(rest, *s + 1 < count)
                .and_then(|packet| decoder.decode_packet(rest, &packet))
                .map(|block| {
                    let start = done.samples.len();
                    done.samples.extend_from_slice(block.samples);
                    (start, block.len)
                });
            done.blocks.push(block);
        }
    }
}

/// Where each stream's blocks are among the workers' results.
#[derive(Clone, Copy)]
struct Layout<'a> {
    /// For each stream, its worker and its place in the worker's group.
    places: &'a [(usize, usize)],
    /// How many streams each worker decodes.
    sizes: &'a [usize],
}

/// Hands batches of packets from `drain` to the workers, two batches ahead, and gives each
/// packet's result to `each` in order.
fn run(
    links: &[Link],
    layout: Layout<'_>,
    out: &mut Output,
    drain: &mut Drain<Vec<u8>>,
    each: &mut impl FnMut(Result<FloatBlock<'_>, Error>) -> ControlFlow<()>,
) -> Result<(), Error> {
    let count = layout.places.len();
    let mut pending = VecDeque::new();
    let mut reading = Ok(());
    loop {
        while reading.is_ok() && pending.len() < 2 {
            let mut packets = Vec::with_capacity(PACKETS);
            for packet in drain.by_ref() {
                match packet {
                    Ok(packet) => packets.push(packet),
                    Err(e) => reading = Err(e),
                }
                if reading.is_err() || packets.len() == PACKETS {
                    break;
                }
            }
            if packets.is_empty() {
                break;
            }
            let splits: Vec<_> = packets.iter().map(|p| split(p, count)).collect();
            let starts = splits.iter().map(|s| Some(s.as_ref().ok()?.0.clone()));
            let job = Arc::new(Job {
                starts: starts.collect(),
                packets,
            });
            for link in links {
                link.jobs
                    .send(Arc::clone(&job))
                    .map_err(|_| Error::Thread)?;
            }
            pending.push_back(splits);
        }
        let Some(splits) = pending.pop_front() else {
            return reading;
        };
        let mut done = Vec::with_capacity(links.len());
        for link in links {
            done.push(link.done.recv().map_err(|_| Error::Thread)?);
        }
        let stopped = deliver(splits, &done, layout, out, each);
        for (link, done) in links.iter().zip(done) {
            // A worker that has gone needs no buffers back.
            let _ = link.back.try_send(done);
        }
        if stopped {
            return Ok(());
        }
    }
}

/// Puts each packet of a batch together from the workers' results `done` and gives it to
/// `each`; gives true if `each` broke.
fn deliver(
    splits: Vec<Result<(Vec<usize>, usize), Error>>,
    done: &[Done],
    layout: Layout<'_>,
    out: &mut Output,
    each: &mut impl FnMut(Result<FloatBlock<'_>, Error>) -> ControlFlow<()>,
) -> bool {
    // How many packets each worker has passed: entries are per packet that split.
    let mut first = 0;
    for split in splits {
        let result = match split {
            Err(e) => Err(e),
            Ok((_, len)) => {
                let result = assemble(done, layout, first, len, out);
                first += 1;
                result
            }
        };
        if each(result).is_break() {
            return true;
        }
    }
    false
}

/// Puts together the packet that is number `packet` among a batch's packets that split, of
/// `len` samples per channel, from the workers' blocks, as [`StreamDecoder::decode`] does.
fn assemble<'a>(
    done: &[Done],
    layout: Layout<'_>,
    packet: usize,
    len: usize,
    out: &'a mut Output,
) -> Result<FloatBlock<'a>, Error> {
    out.start(len);
    let mut result = Ok(());
    for (s, &(w, i)) in layout.places.iter().enumerate() {
        let size = layout.sizes.get(w).copied().unwrap_or(0);
        let Some(done) = done.get(w) else {
            return Err(Error::Thread);
        };
        match done.blocks.get(packet * size + i) {
            Some(Ok((start, block_len))) => {
                let channels = if s < out.coupled { 2 } else { 1 };
                let samples = done
                    .samples
                    .get(*start..*start + usize::from(channels) * block_len);
                let block = FloatBlock {
                    sample_rate: SAMPLE_RATE,
                    channels,
                    len: *block_len,
                    samples: samples.unwrap_or_default(),
                };
                out.place(s, &block);
            }
            Some(Err(e)) => {
                if result.is_ok() {
                    result = Err(e.clone());
                }
            }
            None => return Err(Error::Thread),
        }
    }
    result?;
    Ok(out.finish(len))
}

#[cfg(test)]
mod tests;
