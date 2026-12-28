//! What in a media file belongs to no stream and no header: blocks of data before, after and
//! inside it, each with its place, its size and what it is, and long stretches of zeros where
//! its data should be.

use pieria_core::{Error, Limits, Source};

use crate::kind::Kind;
use crate::part::{Part, read};
use crate::report::{Block, Depth, Empty, Place};
use crate::signature;

/// The smallest block given whatever it holds. Smaller ones are given only if they are a file
/// that has no place in media, such as a program: writers leave small gaps of old data.
const LARGE: u64 = 64 * 1024;

/// The most blocks given: a damaged file can have many.
const MOST: usize = 1000;

/// The fewest zeros in a row given: a download that fills its file in out of order leaves whole
/// pieces of them.
const HOLE: u64 = 1024 * 1024;

/// How far zeros at the end are followed back where not everything is read.
const BACK: u64 = 64 * 1024 * 1024;

/// How much is read at once.
const WINDOW: usize = 256 * 1024;

/// What was found so far in a file.
pub(crate) struct Stray<'a, S: Source + ?Sized> {
    source: &'a S,
    /// Where the source starts in its file, which places are given in.
    base: u64,
    depth: Depth,
    limits: &'a Limits,
    /// The blocks, in the order they were found.
    blocks: Vec<Block>,
    /// Long stretches the file says are padding.
    padding: Vec<(u64, u64)>,
}

impl<'a, S: Source + ?Sized> Stray<'a, S> {
    pub(crate) fn new(source: &'a S, base: u64, depth: Depth, limits: &'a Limits) -> Self {
        Self {
            source,
            base,
            depth,
            limits,
            blocks: Vec::new(),
            padding: Vec::new(),
        }
    }

    /// The file looked at.
    pub(crate) fn source(&self) -> &'a S {
        self.source
    }

    /// Notes padding the file declares, from `at` to `end`: a block if it isn't zeros.
    pub(crate) fn padding(&mut self, at: u64, end: u64) -> Result<(), Error> {
        if end.saturating_sub(at) >= HOLE {
            self.padding.push((at, end));
        }
        self.block(Place::Padding, at, end)
    }

    /// Notes the bytes from `at` to `end`, which nothing accounts for, if they're worth it.
    pub(crate) fn block(&mut self, place: Place, at: u64, end: u64) -> Result<(), Error> {
        self.note(place, at, end, LARGE)
    }

    /// Notes the bytes from `at` to `end` only if they are a file with no place in media.
    pub(crate) fn foreign(&mut self, place: Place, at: u64, end: u64) -> Result<(), Error> {
        self.note(place, at, end, u64::MAX)
    }

    fn note(&mut self, place: Place, at: u64, end: u64, large: u64) -> Result<(), Error> {
        if at >= end || self.blocks.len() >= MOST {
            return Ok(());
        }
        let Some(start) = self.data(at, end)? else {
            return Ok(());
        };
        let kind = signature::detect(&Part::new(self.source, start, end), self.limits)?;
        if end - at >= large || kind.group().is_foreign() {
            self.blocks.push(Block {
                place,
                at,
                size: end - at,
                kind,
                group: kind.group(),
            });
        }
        Ok(())
    }

    /// Notes `size` bytes of data in packets of a stream the file doesn't list, the first at `at`.
    pub(crate) fn undeclared(&mut self, at: u64, size: u64) {
        if size >= LARGE && self.blocks.len() < MOST {
            self.blocks.push(Block {
                place: Place::UndeclaredStream,
                at,
                size,
                kind: Kind::Unknown,
                group: Kind::Unknown.group(),
            });
        }
    }

    /// Where the first byte other than zero is from `at` to `end`; `None` if there is none. Not
    /// everything between is read unless the whole file is.
    fn data(&self, at: u64, end: u64) -> Result<Option<u64>, Error> {
        let mut from = at;
        while from < end {
            let left = usize::try_from(end - from).unwrap_or(usize::MAX);
            let bytes = read(self.source, from, left.min(WINDOW))?;
            if let Some(i) = bytes.iter().position(|b| *b != 0) {
                return Ok(Some(from.saturating_add(i as u64)));
            }
            if bytes.is_empty() {
                break;
            }
            from = from.saturating_add(bytes.len() as u64);
            if self.depth == Depth::StartAndEnd && from < end {
                // Its middle, and its end.
                let last = end.saturating_sub(WINDOW as u64).max(from);
                from = if from < at.midpoint(end) {
                    at.midpoint(end).min(last)
                } else {
                    last
                };
            }
        }
        Ok(None)
    }

    /// What was found, in the file's order.
    pub(crate) fn blocks(mut self) -> Vec<Block> {
        for b in &mut self.blocks {
            b.at = b.at.saturating_add(self.base);
        }
        self.blocks.sort_by_key(|b| b.at);
        self.blocks
    }

    /// The long stretches of zeros that aren't padding: all of them where everything is read, or
    /// one that the file ends with.
    pub(crate) fn empty(&self) -> Result<Vec<Empty>, Error> {
        let size = self.source.size().unwrap_or(0);
        let found = match self.depth {
            Depth::Everything => self.holes(size)?,
            Depth::StartAndEnd => self.tail(size)?.into_iter().collect(),
        };
        let padded = |e: &Empty| {
            let end = e.at.saturating_add(e.size);
            // The zeros around padding, such as those that end a header, may add a few.
            let inside = |p: &(u64, u64)| {
                p.0.max(e.at) < p.1.min(end)
                    && e.size.saturating_sub(p.1.min(end) - p.0.max(e.at)) < HOLE
            };
            self.padding.iter().any(inside)
        };
        let moved = |e: Empty| Empty {
            at: e.at.saturating_add(self.base),
            ..e
        };
        let found = found.into_iter().filter(|e| !padded(e));
        Ok(found.map(moved).collect())
    }

    /// Every stretch of [`HOLE`] zeros or more.
    fn holes(&self, size: u64) -> Result<Vec<Empty>, Error> {
        let (mut out, mut at, mut zeros) = (Vec::new(), 0, 0u64);
        let mut close = |zeros: &mut u64, end: u64| {
            if *zeros >= HOLE && out.len() < MOST {
                out.push(Empty {
                    at: end - *zeros,
                    size: *zeros,
                });
            }
            *zeros = 0;
        };
        while at < size {
            let bytes = read(self.source, at, WINDOW)?;
            if bytes.is_empty() {
                break;
            }
            // A stretch this long fills at least three pieces this size, so only the ends of a
            // piece with other bytes in it matter.
            let first = bytes.iter().position(|b| *b != 0);
            if let Some(first) = first {
                zeros = zeros.saturating_add(first as u64);
                close(&mut zeros, at.saturating_add(first as u64));
                zeros = bytes.iter().rev().take_while(|b| **b == 0).count() as u64;
            } else {
                zeros = zeros.saturating_add(bytes.len() as u64);
            }
            at = at.saturating_add(bytes.len() as u64);
        }
        close(&mut zeros, at);
        Ok(out)
    }

    /// The zeros the file ends with, where there are [`HOLE`] or more. They're followed back for
    /// [`BACK`]; more are taken to run on from where they start, which is found by halving.
    fn tail(&self, size: u64) -> Result<Option<Empty>, Error> {
        const PIECE: u64 = WINDOW as u64;
        // The last byte other than zero in the piece from `at`.
        let last = |at: u64, end: u64| -> Result<Option<u64>, Error> {
            let len = usize::try_from(end.saturating_sub(at)).unwrap_or(WINDOW);
            let bytes = read(self.source, at, len.min(WINDOW))?;
            Ok(bytes.iter().rposition(|b| *b != 0).map(|i| at + i as u64))
        };
        let mut high = size;
        while high > 0 {
            let at = high.saturating_sub(PIECE);
            if let Some(last) = last(at, high)? {
                high = last.saturating_add(1);
                break;
            }
            high = at;
            if size - high >= BACK {
                // Other bytes somewhere before the piece `low`, or none before it.
                let (mut low, mut end) = (0, high / PIECE);
                while low < end {
                    let middle = low.midpoint(end);
                    match last(middle * PIECE, high)? {
                        Some(_) => low = middle + 1,
                        None => end = middle,
                    }
                }
                let before = (end * PIECE).saturating_sub(PIECE);
                high = last(before, high)?.map_or(before, |last| last + 1);
                break;
            }
        }
        let size = size - high;
        Ok((size >= HOLE).then_some(Empty { at: high, size }))
    }
}

/// Where the tags that follow a music file's frames end, from byte `at`: ID3v1's 128 bytes,
/// APE's, and Lyrics3's, in any order.
pub(crate) fn tags_end<S: Source + ?Sized>(source: &S, mut at: u64) -> Result<u64, Error> {
    let size = source.size().unwrap_or(0);
    loop {
        let head = read(source, at, 32)?;
        let left = size.saturating_sub(at);
        let len = if head.starts_with(b"TAG") && left == 128 {
            128
        } else if head.starts_with(b"APETAGEX") {
            // Its size counts its items and footer. Flags of the footer have the top bits clear;
            // a header's 32 bytes come on top.
            let header = head.get(23).is_some_and(|b| b & 0x20 != 0);
            let items = signature::le32(&head, 12).map_or(0, u64::from);
            items.saturating_add(if header { 32 } else { 0 }).max(32)
        } else if head.starts_with(b"LYRICSBEGIN") {
            let text = read(source, at, 1024 * 1024)?;
            match text
                .windows(9)
                .position(|w| w == b"LYRICS200" || w == b"LYRICSEND")
            {
                Some(i) => i as u64 + 9,
                None => return Ok(at),
            }
        } else if let Some(end) = pieria_probe::id3_end(&head) {
            end
        } else {
            return Ok(at);
        };
        if len > left {
            return Ok(at);
        }
        at = at.saturating_add(len);
    }
}

#[cfg(test)]
mod tests;
