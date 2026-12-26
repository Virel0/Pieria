//! How many frames a hole in an AVI stream held, where some don't decode. In turn:
//!
//! - Where each chunk is a frame, the chunks' numbers say.
//! - Frames that still have their headers are counted by them.
//! - The rest are taken for as many as fit in their bytes. Where frames vary in size that's a guess
//!   which would leave all later sound early or late, so where the file stores the sound beside its
//!   pictures, that's looked at too: the sound keeps its distance to them, seen over some chunks
//!   before the hole and after it. It's followed where the two differ by more than that
//!   distance varies.

use std::collections::VecDeque;

use pieria_avi::{Entry, StreamKind, Timeline, read_chunk};
use pieria_core::{Error, Source};

use super::Input;
use crate::frames::{Framing, LEAST};
use crate::sink::{Count, Lost, Places};

/// The chunks looked at on either side of a hole, the fewest that say anything, and the most of
/// their bytes.
const CHUNKS: usize = 32;
const FEWEST: usize = 4;
const BYTES: usize = 256 << 10;

/// The most holes looked past, so that a file of nothing else isn't read over and over.
const LOOKS: usize = 1024;

/// What says how many frames each hole of a stream held.
pub(super) struct Holes<'a, S: ?Sized> {
    input: &'a Input<'a, S>,
    framing: Option<Framing>,
    /// Whether the header says that a chunk is a frame, and the rate the stream decodes at.
    by_chunk: bool,
    rate: f64,
    /// Where in the file the decode started.
    from: u64,
    /// The stream's chunks that hold data by their place in the file, each with its number: made at the
    /// first hole.
    chunks: Vec<(Entry, u64)>,
    /// The last chunks' places, and the sample the first frame of each starts at.
    before: VecDeque<(u64, u64)>,
    looks: usize,
}

/// Chunks past a hole.
struct After {
    /// Each one's place in the file, and the frames between the hole and the first in it.
    chunks: Vec<(u64, u64)>,
    /// The bytes a frame takes.
    size: Option<f64>,
}

impl<'a, S: Source + ?Sized> Holes<'a, S> {
    /// For the stream of `input`, whose frames start as `framing` says, counted as `count` says and
    /// decoded from byte `from` of the file.
    pub(super) fn new(
        input: &'a Input<'a, S>,
        framing: Option<Framing>,
        count: Option<&(Count, bool)>,
        from: u64,
    ) -> Self {
        Self {
            input,
            framing,
            by_chunk: count.is_some_and(|c| c.1),
            rate: count.map_or(0.0, |c| f64::from(c.0.rate)),
            from,
            chunks: Vec::new(),
            before: VecDeque::with_capacity(CHUNKS),
            looks: 0,
        }
    }

    /// Lists the stream's chunks, once.
    fn list(&mut self) {
        if !self.chunks.is_empty() {
            return;
        }
        let mut clock = Timeline::new(self.input.stream);
        let entries = self.input.index.streams.get(self.input.place);
        for entry in entries.into_iter().flatten() {
            if let Some((number, _)) = clock.place(entry.size)
                && entry.size > 0
            {
                self.chunks.push((*entry, number));
            }
        }
        self.chunks.sort_by_key(|c| c.0.offset);
    }

    /// Where among the chunks the one that holds the file's byte `at` is.
    fn holding(&self, at: u64) -> Option<usize> {
        let past = self.chunks.partition_point(|c| c.0.offset <= at);
        past.checked_sub(1)
    }

    /// The chunks between two frames that are a chunk each, or before the first one.
    fn between(&self, lost: &Lost) -> Option<u64> {
        let chunk = |at| self.holding(at).and_then(|n| self.chunks.get(n));
        let (next, number) = chunk(lost.place)?;
        if next.offset != lost.place {
            return None;
        }
        let (place, bytes) = lost.after;
        if bytes == 0 {
            // The decode started at a chunk.
            let (_, first) = chunk(self.from).or(self.chunks.first())?;
            return Some(number.saturating_sub(*first));
        }
        let (last, before) = chunk(place)?;
        let whole = last.offset == place && (last.size as usize).abs_diff(bytes) < LEAST;
        whole.then(|| number.saturating_sub(before.saturating_add(1)))
    }

    /// Looks at the chunks from the frame at `place` on, by the headers of their frames.
    fn after(&self, place: u64) -> Result<After, Error> {
        let mut after = After {
            chunks: Vec::new(),
            size: None,
        };
        let (Some(framing), Some(first)) = (self.framing, self.holding(place)) else {
            return Ok(after);
        };
        let mut data = Vec::new();
        let mut starts = VecDeque::new();
        for (n, (entry, _)) in (0..CHUNKS).zip(self.chunks.iter().skip(first)) {
            if data.len().saturating_add(entry.size as usize) > BYTES {
                break;
            }
            let own = read_chunk(self.input.source, entry, self.input.limits)?;
            let from = match n {
                0 => usize::try_from(place - entry.offset).unwrap_or(usize::MAX),
                _ => {
                    starts.push_back((data.len(), entry.offset));
                    0
                }
            };
            data.extend_from_slice(own.get(from..).unwrap_or_default());
            pieria_core::buffers::give(own);
        }
        let (mut at, mut frames) = (0, 0u32);
        while let Some(length) = data.get(at..).and_then(|d| framing.length(d)) {
            while let Some((_, chunk)) = starts.pop_front_if(|s| s.0 <= at) {
                after.chunks.push((chunk, u64::from(frames)));
            }
            at = at.saturating_add(length);
            frames += 1;
        }
        after.size = (frames > 0).then(|| at as f64 / f64::from(frames));
        Ok(after)
    }

    /// When the picture stored last before the file's byte `at` is shown, in the audio's samples.
    fn picture(&self, at: u64) -> Option<f64> {
        let mut streams = self.input.avi.streams.iter().zip(&self.input.index.streams);
        let (stream, entries) =
            streams.find(|(s, e)| s.kind == StreamKind::Video && s.rate > 0 && !e.is_empty())?;
        let shown = entries.partition_point(|e| e.offset < at) as f64;
        Some(shown * f64::from(stream.scale) / f64::from(stream.rate) * self.rate)
    }

    /// How far the sound in `chunks` is ahead of the pictures beside it: the mean, and how far that
    /// may be off.
    fn ahead(&self, chunks: impl Iterator<Item = (u64, f64)>) -> Option<(f64, f64)> {
        let ahead: Option<Vec<f64>> = chunks
            .map(|(place, sample)| Some(sample - self.picture(place)?))
            .collect();
        let ahead = ahead.filter(|a| a.len() >= FEWEST)?;
        let count = ahead.len() as f64;
        let (least, most) = ahead
            .iter()
            .fold((f64::MAX, f64::MIN), |(l, m), &a| (l.min(a), m.max(a)));
        Some((
            ahead.iter().sum::<f64>() / count,
            (most - least) / count.sqrt(),
        ))
    }

    /// The frames of the `lost` bytes without a header.
    fn loose(&self, lost: &Lost, next: u64, len: u64) -> Result<u64, Error> {
        let after = self.after(lost.place)?;
        let mean = after.size.map_or(lost.mean, |a| (a + lost.mean) / 2.0);
        let loose = lost.loose as f64;
        let by_bytes = (loose / mean.max(1.0)).round();
        let len = len.max(1) as f64;
        let next = next as f64 + lost.frames as f64 * len;
        let before = self.ahead(self.before.iter().map(|&(p, s)| (p, s as f64)));
        let after = after.chunks.iter();
        let after = self.ahead(after.map(|&(p, frames)| (p, next + frames as f64 * len)));
        let (Some(before), Some(after)) = (before, after) else {
            return Ok(by_bytes as u64);
        };
        let by_pictures = (before.0 - after.0) / len;
        let fits = (0.0..=loose / LEAST as f64).contains(&by_pictures.round());
        let differs = (by_pictures - by_bytes).abs() * len > (before.1 + after.1).max(len / 2.0);
        Ok(if fits && differs {
            by_pictures.round() as u64
        } else {
            by_bytes as u64
        })
    }
}

impl<S: Source + ?Sized> Places for Holes<'_, S> {
    fn starts(&mut self, chunk: u64, sample: u64) {
        if self.before.len() == CHUNKS {
            self.before.pop_front();
        }
        self.before.push_back((chunk, sample));
    }

    fn lost(&mut self, lost: &Lost, next: u64, len: u64) -> u64 {
        self.list();
        if self.by_chunk
            && let Some(chunks) = self.between(lost)
        {
            return chunks;
        }
        // Before the first frame, only the chunks' numbers say anything.
        if lost.after.1 == 0 {
            return 0;
        }
        let by_bytes = (lost.loose as f64 / lost.mean.max(1.0)).round() as u64;
        self.looks += 1;
        let loose = match lost.loose {
            ..LEAST => 0,
            _ if self.looks > LOOKS => by_bytes,
            // What can't be read here ends the decode where it's read next.
            _ => self.loose(lost, next, len).unwrap_or(by_bytes),
        };
        lost.frames.saturating_add(loose)
    }
}
