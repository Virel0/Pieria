//! Encoding whole frames: each element of the frame in the order the cookie description gives
//! for its channel count, then the end tag.

use super::Settings;
use super::element::{Shape, Work};
use super::writer::BitWriter;

/// The elements of a frame of each channel count, 1 to 8: 1 for a channel, 2 for a pair.
const LAYOUTS: [&[u8]; 8] = [
    &[1],
    &[2],
    &[1, 2],
    &[1, 2, 1],
    &[1, 2, 2],
    &[1, 2, 2, 1],
    &[1, 2, 2, 1, 1],
    &[1, 2, 2, 2, 1],
];

/// The end tag.
const END: u32 = 7;

/// Frames to encode: `count` of them in `pending`, each planar in `frame_length` places per
/// channel, all whole but the last, which holds `last` samples per channel.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Job<'a> {
    pub(crate) settings: &'a Settings,
    pub(crate) pending: &'a [i32],
    pub(crate) count: usize,
    pub(crate) last: usize,
}

impl Job<'_> {
    /// Frame `f`'s samples per channel.
    pub(crate) fn len(&self, f: usize) -> usize {
        if f + 1 == self.count {
            self.last
        } else {
            self.settings.frame_length as usize
        }
    }
}

/// One thread's room for work, and the frames it encoded last.
#[derive(Debug, Default)]
pub(crate) struct Worker {
    work: Work,
    writer: BitWriter,
    /// The frames' bytes, one after another, and each one's end and samples per channel.
    out: Vec<u8>,
    ends: Vec<(usize, usize)>,
}

impl Worker {
    /// Encodes frames `from` to `to` of `job`, in place of the ones it held.
    pub(crate) fn encode(&mut self, job: &Job<'_>, from: usize, to: usize) {
        self.out.clear();
        self.ends.clear();
        for f in from..to {
            let n = job.len(f);
            self.frame(job, f, n);
            self.out.extend_from_slice(self.writer.bytes());
            self.ends.push((self.out.len(), n));
        }
    }

    /// The frames encoded last, with their samples per channel.
    pub(crate) fn frames(&self) -> impl Iterator<Item = (&[u8], usize)> {
        let mut start = 0;
        self.ends.iter().map(move |&(end, n)| {
            let data = self.out.get(start..end).unwrap_or_default();
            start = end;
            (data, n)
        })
    }

    /// Writes frame `f`, of `n` samples per channel, into the writer.
    fn frame(&mut self, job: &Job<'_>, f: usize, n: usize) {
        let settings = job.settings;
        let size = settings.frame_length as usize;
        let channels = usize::from(settings.channels);
        let layout = LAYOUTS.get(channels - 1).copied().unwrap_or_default();
        self.writer.clear();
        let mut first = 0;
        let mut instances = [0u32; 2];
        for &width in layout {
            let tag = u32::from(width - 1);
            let channel = |c: usize| {
                let at = (f * channels + c) * size;
                job.pending.get(at..at + n).unwrap_or_default()
            };
            let pair = [channel(first), channel(first + usize::from(width) - 1)];
            let instance = instances.get_mut(tag as usize).map_or(0, |i| {
                *i += 1;
                *i - 1
            });
            let shape = Shape {
                tag,
                instance,
                depth: u32::from(settings.bit_depth),
                len: n,
                sized: n < size,
            };
            self.work.encode(pair, shape, &mut self.writer);
            first += usize::from(width);
        }
        self.writer.put(END, 3);
        self.writer.align();
    }
}
