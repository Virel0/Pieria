//! The data chunks of chosen streams, in the order the file holds them, each placed on its
//! stream's clock: for the jobs that copy a file or read its first frames.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source, read_exact_at};

use crate::{Avi, Entry, Index, Stream, StreamKind, is_keyframe};

/// Where a stream's chunks fall on its clock, whose tick is `scale / rate` seconds, counted from
/// its header's start. An audio stream whose samples have a set size ([`Stream::sample_size`]
/// above zero, as PCM has) counts them by its chunks' bytes; any other counts a sample a chunk,
/// as Microsoft's description of `dwSampleSize` says. Video counts a frame a chunk whatever
/// its sample size says, as each chunk holds one frame. An empty audio chunk takes no time, and
/// an empty video chunk is a frame shown again, taking its own, as ffmpeg times them
/// (`docs/observations/avi.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
    sample_size: u32,
    audio: bool,
    start: u64,
    /// Samples, or bytes for a stream counted in bytes, so far.
    done: u64,
}

impl Timeline {
    /// The clock of `stream`, at its start.
    pub fn new(stream: &Stream) -> Self {
        Self {
            sample_size: stream.sample_size,
            audio: stream.kind == StreamKind::Audio,
            start: u64::from(stream.start),
            done: 0,
        }
    }

    /// When the stream's next chunk, of `size` bytes, starts, and how long it lasts, in the
    /// stream's ticks; None for an empty audio chunk.
    pub fn place(&mut self, size: u32) -> Option<(u64, u64)> {
        if self.sample_size == 0 || !self.audio {
            if size == 0 && self.audio {
                return None;
            }
            let at = self.start.saturating_add(self.done);
            self.done = self.done.saturating_add(1);
            return Some((at, 1));
        }
        let per = u64::from(self.sample_size);
        let first = self.done / per;
        self.done = self.done.saturating_add(u64::from(size));
        let end = self.done / per;
        Some((self.start.saturating_add(first), end - first))
    }
}

/// One data chunk, with its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Its stream's place in [`Avi::streams`].
    pub stream: usize,
    /// When it starts, in the stream's ticks.
    pub time: u64,
    /// How long it lasts, in the stream's ticks.
    pub duration: u64,
    /// Whether it's a keyframe, by the index, or by its data where the index doesn't say.
    pub keyframe: bool,
    /// Where its data starts in the file.
    pub offset: u64,
    /// Its data.
    pub data: Vec<u8>,
}

/// Reads the data of the chunk `entry` within `limits`.
pub fn read_chunk<S: Source + ?Sized>(
    source: &S,
    entry: &Entry,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let len = limits.allocation(u64::from(entry.size), entry.offset)?;
    let mut data = pieria_core::buffers::take(len);
    read_exact_at(source, entry.offset, &mut data)?;
    Ok(data)
}

/// Calls `each` with every chunk holding data of the streams `streams` (places in
/// [`Avi::streams`]) whose data starts at or after byte `from`, such as a keyframe's offset,
/// until they end or `each` says to stop. Each stream's come in its index's order, and the
/// streams' are taken by where in the file their next one is: the file's order, for an index
/// that lists each stream's chunks in order. Chunks before `from` still count on their streams'
/// clocks. Within `limits`.
pub fn each_chunk<S: Source + ?Sized>(
    source: &S,
    avi: &Avi,
    index: &Index,
    streams: &[usize],
    from: u64,
    limits: &Limits,
    mut each: impl FnMut(Chunk) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let mut heads = Vec::with_capacity(streams.len());
    for &n in streams {
        let (Some(stream), Some(entries)) = (avi.streams.get(n), index.streams.get(n)) else {
            return Err(Error::Invalid {
                at: 0,
                what: "a stream the file doesn't have",
            });
        };
        heads.push((n, stream, entries.iter(), Timeline::new(stream)));
    }
    let mut next: Vec<Option<&Entry>> = heads.iter_mut().map(|h| h.2.next()).collect();
    loop {
        let first = next
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.map(|e| (i, e.offset)))
            .min_by_key(|&(_, at)| at);
        let Some((i, _)) = first else {
            return Ok(());
        };
        let (Some((n, stream, entries, timeline)), Some(slot)) =
            (heads.get_mut(i), next.get_mut(i))
        else {
            return Ok(());
        };
        let Some(entry) = slot.take() else {
            return Ok(());
        };
        *slot = entries.next();
        let Some((time, duration)) = timeline.place(entry.size) else {
            continue;
        };
        if entry.size == 0 || entry.offset < from {
            continue;
        }
        let data = read_chunk(source, entry, limits)?;
        let keyframe = entry.keyframe.unwrap_or_else(|| is_keyframe(stream, &data));
        let chunk = Chunk {
            stream: *n,
            time,
            duration,
            keyframe,
            offset: entry.offset,
            data,
        };
        if each(chunk)?.is_break() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests;
