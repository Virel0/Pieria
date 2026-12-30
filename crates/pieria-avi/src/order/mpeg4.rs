//! MPEG-4 Part 2's order: a B-frame is shown before the reference frame decoded just before it, and
//! reference frames in the order they're decoded; and DivX's "packed bitstream" taken apart, where
//! a chunk holds a frame and the B-frames shown before it, and the chunks after it stand in for
//! them (`docs/observations/avi.md`).

use std::collections::VecDeque;

use pieria_headers::mpeg4::{Mpeg4Layer, PictureType, find_layer, pictures};

use super::Reorder;

/// Works out an MPEG-4 Part 2 stream's presentation times, a frame at a time in decode order.
#[derive(Debug, Default)]
pub struct Mpeg4Order {
    reorder: Reorder,
    /// The reference frames so far.
    references: i64,
    /// The decode times of the B-frames held.
    between: Vec<u64>,
}

impl Mpeg4Order {
    /// How many frames may come before a frame's presentation time is known: a reference frame's is
    /// once the next one comes.
    pub fn window(&self) -> usize {
        1
    }

    /// Takes the next frame in decode order, decoded at `decode`, and gives the frames whose
    /// presentation times are now known: each one's decode time and presentation time.
    pub fn push(&mut self, decode: u64, frame: &[u8]) -> Vec<(u64, u64)> {
        let between = pictures(frame)
            .next()
            .is_some_and(|(_, kind)| kind == PictureType::B);
        if !between {
            self.references = self.references.saturating_add(1);
        }
        let count = self.references.saturating_mul(2) - i64::from(between);
        if between {
            self.between.push(decode);
        }
        let shown = self.reorder.push(decode, count, false, self.window());
        self.timed(shown)
    }

    /// Gives the frames still held, at the stream's end.
    pub fn finish(&mut self) -> Vec<(u64, u64)> {
        let shown = self.reorder.finish();
        self.timed(shown)
    }

    /// `shown` with each B-frame no sooner than a frame before it's decoded: that is its time, and
    /// where frames were dropped before it, the first frame's time left is one of theirs.
    fn timed(&mut self, mut shown: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
        for (decode, at) in &mut shown {
            if let Some(i) = self.between.iter().position(|b| b == decode) {
                self.between.swap_remove(i);
                *at = (*at).max(decode.saturating_sub(1));
            }
        }
        shown
    }
}

/// The most frames waiting for a chunk that stands in for them: more than any encoder packs. Past
/// it a chunk's frames stay together, so that no file has more wait.
const MOST_WAITING: usize = 16;

/// A frame with the place of its own it's decoded at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpacked {
    /// The decode time of the chunk whose place it takes.
    pub decode: u64,
    /// Whether decoding can start at it.
    pub keyframe: bool,
    /// Its data.
    pub data: Vec<u8>,
}

/// Takes DivX's packed bitstream apart: given a stream's chunks in turn, gives each chunk's place
/// one frame. A chunk of several frames keeps its first, and the others go to the chunks after it
/// that hold none: a picture's header with no picture, or no bytes. Chunks of one frame come out as
/// they are.
#[derive(Debug, Default)]
pub struct Unpacker {
    layer: Option<Mpeg4Layer>,
    waiting: VecDeque<(Vec<u8>, bool)>,
    /// The place after the last one given.
    next: u64,
}

impl Unpacker {
    /// An unpacker for a stream starting at a keyframe, whose headers `setup` holds.
    pub fn new(setup: &[u8]) -> Self {
        Self {
            layer: find_layer(setup),
            ..Self::default()
        }
    }

    /// Takes the next chunk that holds any bytes, decoded at `decode`, `keyframe` or not, and gives
    /// the frames whose places are now known.
    pub fn take(&mut self, decode: u64, mut data: Vec<u8>, keyframe: bool) -> Vec<Unpacked> {
        let mut out = Vec::with_capacity(1);
        // The chunks of no bytes since the last.
        while self.next < decode && !self.waiting.is_empty() {
            self.give(&mut out);
        }
        self.next = decode;
        self.layer = find_layer(&data).or(self.layer);
        if self.waiting.is_empty() || !self.stands_in(&data) {
            let starts: Vec<(usize, PictureType)> = pictures(&data).collect();
            let mut rest = Vec::new();
            if self.waiting.len() < MOST_WAITING {
                for &(at, kind) in starts.iter().skip(1).rev() {
                    rest.push((data.split_off(at), kind == PictureType::I));
                }
            }
            self.waiting.push_back((data, keyframe));
            self.waiting.extend(rest.into_iter().rev());
        }
        self.give(&mut out);
        out
    }

    /// How many frames wait for a chunk that stands in for them.
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// Whether the chunk `data` holds no picture, only the headers of ones left out.
    pub fn stands_in(&self, data: &[u8]) -> bool {
        pictures(data).all(|(at, _)| {
            let picture = data.get(at..).unwrap_or_default();
            self.layer.is_some_and(|l| !l.coded(picture))
        })
    }

    /// The frames no chunk held a place for, at the stream's end.
    pub fn finish(&mut self) -> Vec<Unpacked> {
        let mut out = Vec::new();
        while !self.waiting.is_empty() {
            self.give(&mut out);
        }
        out
    }

    /// Gives the first frame waiting the next place.
    fn give(&mut self, out: &mut Vec<Unpacked>) {
        if let Some((data, keyframe)) = self.waiting.pop_front() {
            out.push(Unpacked {
                decode: self.next,
                keyframe,
                data,
            });
        }
        self.next = self.next.saturating_add(1);
    }
}

#[cfg(test)]
mod tests;
