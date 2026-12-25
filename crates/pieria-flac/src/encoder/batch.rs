//! Encoding a batch of frames on several threads (`docs/decisions/threads.md`): the workers take
//! the frames one at a time, whichever is next, while the calling thread works out the audio's
//! MD5, which only one thread can, and then helps with what's left. A frame depends on nothing
//! but its samples and its number, so the frames are the same whoever encodes them. A worker
//! whose thread can't be started leaves its frames to the others.

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use pieria_core::Error;
use pieria_core::audio::Block;

use super::Settings;
use super::frame::FrameWriter;
use super::header::Header;
use super::settings::Tools;
use crate::md5::{BlockMd5, Md5};

/// Frames to encode: `count` of them in `pending`, each planar in `block_size` places per
/// channel, but the last, which holds `last` samples per channel, one channel right after
/// another.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Job<'a> {
    pub(crate) settings: &'a Settings,
    pub(crate) tools: &'a Tools,
    pub(crate) pending: &'a [i32],
    pub(crate) count: usize,
    pub(crate) last: usize,
    /// The first frame's number.
    pub(crate) number: u32,
}

impl<'a> Job<'a> {
    /// Frame `f`'s samples, planar, and how many each channel has.
    fn frame(&self, f: usize) -> (&'a [i32], usize) {
        let size = usize::from(self.settings.block_size);
        let channels = usize::from(self.settings.channels);
        let n = if f + 1 == self.count { self.last } else { size };
        let at = f * channels * size;
        let samples = self.pending.get(at..at + n * channels);
        (samples.unwrap_or_default(), n)
    }

    /// Adds every frame's samples to `md5`, in order.
    fn sum(&self, md5: &mut Md5) {
        for f in 0..self.count {
            let (samples, len) = self.frame(f);
            Block {
                sample_rate: self.settings.sample_rate,
                bits_per_sample: self.settings.bits_per_sample,
                channels: self.settings.channels,
                len,
                samples,
            }
            .update_md5(md5);
        }
    }
}

/// A frame encoded: its place in the batch, its bytes in its worker's, and its samples per
/// channel.
#[derive(Debug)]
struct Made {
    place: usize,
    bytes: Range<usize>,
    samples: usize,
}

/// One thread's room for work, and the frames it encoded last.
#[derive(Debug, Default)]
pub(crate) struct Worker {
    writer: FrameWriter,
    out: Vec<u8>,
    made: Vec<Made>,
}

impl Worker {
    /// Encodes `job`'s frames from the one `next` counts to, until none is left.
    fn encode(&mut self, job: &Job<'_>, next: &AtomicUsize) {
        loop {
            let place = next.fetch_add(1, Ordering::Relaxed);
            if place >= job.count {
                return;
            }
            let (planar, samples) = job.frame(place);
            let header = Header {
                block_size: samples as u32,
                sample_rate: job.settings.sample_rate,
                channel_code: 0,
                bits_per_sample: job.settings.bits_per_sample,
                number: job.number.saturating_add(place as u32),
            };
            let from = self.out.len();
            self.out
                .extend_from_slice(self.writer.encode(planar, &header, job.tools));
            self.made.push(Made {
                place,
                bytes: from..self.out.len(),
                samples,
            });
        }
    }
}

/// Encodes `job`'s frames on `workers`, one thread each beyond the first, which runs on the
/// calling thread once it has added the samples to `md5`.
pub(crate) fn encode(workers: &mut [Worker], job: &Job<'_>, md5: &mut Md5) -> Result<(), Error> {
    for worker in workers.iter_mut() {
        worker.out.clear();
        worker.made.clear();
    }
    let next = &AtomicUsize::new(0);
    let Some((mine, others)) = workers.split_first_mut() else {
        return Ok(());
    };
    if job.count < 2 {
        job.sum(md5);
        mine.encode(job, next);
        return Ok(());
    }
    let ended = thread::scope(|scope| {
        let handles: Vec<_> = others
            .iter_mut()
            .map_while(|worker| {
                thread::Builder::new()
                    .spawn_scoped(scope, move || worker.encode(job, next))
                    .ok()
            })
            .collect();
        job.sum(md5);
        mine.encode(job, next);
        // Every thread is joined, so that a panic in one stays there.
        handles.into_iter().filter_map(|h| h.join().err()).count() == 0
    });
    if ended { Ok(()) } else { Err(Error::Thread) }
}

/// The batch's frames in order, from the `workers` that encoded them: each one's bytes and
/// samples per channel.
pub(crate) fn frames(workers: &[Worker]) -> impl Iterator<Item = (&[u8], usize)> {
    let mut made: Vec<(&Worker, &Made)> = workers
        .iter()
        .flat_map(|w| w.made.iter().map(move |m| (w, m)))
        .collect();
    made.sort_unstable_by_key(|(_, m)| m.place);
    made.into_iter().map(|(w, m)| {
        let bytes = w.out.get(m.bytes.clone()).unwrap_or_default();
        (bytes, m.samples)
    })
}
