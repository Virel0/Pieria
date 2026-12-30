//! The decoder's front: the stream split at its start codes, each header read as it comes, and the
//! pictures handed on to be decoded and given out in display order.

use std::collections::VecDeque;
use std::sync::Arc;

use pieria_core::{Error, Limit, Limits};
use pieria_mpeg2::parts::Bits;

use crate::headers::{self, Colour, Header, Layer, PictureType, Sequence};
use crate::output::{Meta, Picture, Stats};
use crate::pictures::Pictures;
use crate::threaded::Workers;

/// Start codes.
const LAYERS: std::ops::RangeInclusive<u8> = 0x20..=0x2F;
const GROUP: u8 = 0xB3;
const VISUAL_OBJECT: u8 = 0xB5;
const PICTURE: u8 = 0xB6;
/// The start codes of a sequence of objects and its end, and of an object: headers that say nothing
/// decoding needs, after which no picture goes on.
const FIRST_SYSTEM: u8 = 0xB0;

/// Decodes an MPEG-4 Part 2 video stream to frames in display order.
///
/// Feed it the stream's bytes in pieces of any size with [`Decoder::push`], then call
/// [`Decoder::finish`]; each frame comes out through the callback as soon as it can. A piece that is
/// known to end a picture, as a file's frame does, may be followed by [`Decoder::end_of_frame`], so
/// that the picture needn't wait for the next one's start code.
#[derive(Debug)]
pub struct Decoder {
    limits: Limits,
    /// Bytes not yet done with, from the start code of the unit being read.
    buffer: Vec<u8>,
    /// Where `buffer` starts in the stream.
    base: u64,
    /// How far `buffer` has been searched for the next start code.
    searched: usize,
    colour: Colour,
    layer: Option<Arc<Layer>>,
    clock: Clock,
    pub(crate) pictures: Pictures,
    tags: Tags,
}

/// The tags of the bytes in the buffer ([`Decoder::set_tag`]).
#[derive(Debug, Default)]
struct Tags {
    next: Option<u64>,
    /// Where in the stream the bytes of each tag start, in order.
    from: VecDeque<(u64, Option<u64>)>,
}

impl Tags {
    /// Notes that the bytes pushed from `at` on have the tag set last.
    fn note(&mut self, at: u64) {
        if self.from.back().is_none_or(|(_, tag)| *tag != self.next) {
            self.from.push_back((at, self.next));
        }
    }

    /// The tag of the byte at `at`, which none asked for later comes before.
    fn at(&mut self, at: u64) -> Option<u64> {
        while self.from.get(1).is_some_and(|(from, _)| *from <= at) {
            self.from.pop_front();
        }
        self.from.front().and_then(|(_, tag)| *tag)
    }
}

/// The seconds pictures count their times from.
#[derive(Debug, Clone, Copy, Default)]
struct Clock {
    /// Of the last picture that was not a B-picture, and of the one before.
    last: i64,
    before: i64,
}

impl Decoder {
    /// A decoder that works on the calling thread alone, within `limits`.
    pub fn new(limits: Limits) -> Self {
        Self::with(limits, None)
    }

    pub(crate) fn with(limits: Limits, workers: Option<Workers>) -> Self {
        Self {
            limits,
            buffer: Vec::new(),
            base: 0,
            searched: 0,
            colour: Colour::default(),
            layer: None,
            clock: Clock::default(),
            pictures: Pictures::new(limits, workers),
            tags: Tags::default(),
        }
    }

    /// The stream being decoded, once its headers have come.
    pub fn sequence(&self) -> Option<&Sequence> {
        self.layer.as_ref().map(|l| &l.sequence)
    }

    /// What the decoder has done so far.
    pub fn stats(&self) -> Stats {
        self.pictures.stats
    }

    /// Tags the bytes pushed from now on with `tag`, such as the place of the frame of a file they
    /// came from: the frames whose picture header they hold carry it when given out.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tags.next = tag;
    }

    /// Decodes `data`, the stream's next bytes, giving `out` each frame that is ready. Fails on a
    /// stream it can't go on with. Damage within pictures isn't an error: what it hides is taken from
    /// the frame before, and counted.
    pub fn push(&mut self, data: &[u8], out: &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error> {
        if self.buffer.len().saturating_add(data.len()) as u64 > self.limits.max_allocation {
            return Err(Error::TooLarge {
                at: self.base,
                limit: Limit::Allocation,
            });
        }
        if data.is_empty() {
            return Ok(());
        }
        self.tags.note(self.base + self.buffer.len() as u64);
        self.buffer.extend_from_slice(data);
        self.units(false, out)
    }

    /// Takes what was pushed to end a picture.
    pub fn end_of_frame(&mut self, out: &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error> {
        self.units(true, out)
    }

    /// Decodes what is left of the stream and gives `out` the last frames.
    pub fn finish(&mut self, out: &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error> {
        let ended = self.units(true, out);
        let flushed = self.pictures.flush(out);
        ended.and(flushed)
    }

    /// Handles every whole unit in the buffer; at the `end` of what there is, the last one too.
    fn units(&mut self, end: bool, out: &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error> {
        let mut start = match find_start(&self.buffer, 0) {
            Some(s) => s,
            None => {
                // Nothing before a start code belongs to a unit: keep only what could begin one.
                let keep = if end { 0 } else { self.buffer.len().min(2) };
                self.drain(self.buffer.len() - keep);
                return Ok(());
            }
        };
        loop {
            let next = match find_start(&self.buffer, self.searched.max(start + 3)) {
                Some(n) => n,
                None if end => self.buffer.len(),
                None => {
                    self.searched = self.buffer.len().saturating_sub(2).max(start + 3);
                    break;
                }
            };
            if start + 4 <= next {
                let buffer = std::mem::take(&mut self.buffer);
                let unit = self.unit(&buffer, start, next, out);
                self.buffer = buffer;
                if unit.is_err() {
                    self.drain(next);
                    // What the workers still have comes out first, as it would have without them.
                    return self.pictures.give(0, out).and(unit);
                }
            }
            start = next;
            if start >= self.buffer.len() {
                break;
            }
        }
        self.drain(start);
        Ok(())
    }

    /// Drops the buffer's first `n` bytes.
    fn drain(&mut self, n: usize) {
        let n = n.min(self.buffer.len());
        self.buffer.drain(..n);
        self.base += n as u64;
        self.tags.at(self.base);
        self.searched = self.searched.saturating_sub(n);
    }

    /// Handles the unit of `buffer` whose start code is at `start` and which ends at `end`.
    fn unit(
        &mut self,
        buffer: &[u8],
        start: usize,
        end: usize,
        out: &mut dyn FnMut(&Picture<'_>),
    ) -> Result<(), Error> {
        let at = self.base + start as u64;
        let code = buffer.get(start + 3).copied().unwrap_or(0xFF);
        let body = buffer.get(start + 4..end).unwrap_or_default();
        match code {
            VISUAL_OBJECT => self.colour = headers::visual_object(body),
            PICTURE => return self.picture(body, at, out),
            GROUP => {
                let mut b = Bits::new(body);
                let (hours, minutes) = (b.read(5), b.read(6));
                b.skip(1);
                self.clock.last = i64::from(hours * 3600 + minutes * 60 + b.read(6));
            }
            c if LAYERS.contains(&c) => {
                let layer = headers::layer(body, at, self.colour)?;
                if self.layer.as_deref() != Some(&layer) {
                    self.pictures.start(&layer.sequence, out)?;
                    self.layer = Some(Arc::new(layer));
                }
            }
            c if c < FIRST_SYSTEM && c > 0x2F => {}
            _ => {}
        }
        Ok(())
    }

    /// Handles a picture.
    fn picture(
        &mut self,
        body: &[u8],
        at: u64,
        out: &mut dyn FnMut(&Picture<'_>),
    ) -> Result<(), Error> {
        let Some(layer) = &self.layer else {
            self.pictures.stats.skipped += 1;
            return Ok(());
        };
        let layer = Arc::clone(layer);
        let mut b = Bits::new(body);
        let header = match headers::picture(&mut b, &layer, at) {
            Ok(h) => h,
            Err(e @ Error::Unsupported { .. }) => return Err(e),
            Err(_) => {
                self.pictures.stats.skipped += 1;
                return Ok(());
            }
        };
        let time = self.time(&header, &layer);
        if !header.coded {
            self.pictures.stats.empty += 1;
            return Ok(());
        }
        let tag = self.tags.at(at);
        let meta = Meta {
            kind: header.kind,
            time,
            top_field_first: header.top_field_first,
            concealed: 0,
            tag,
        };
        self.pictures
            .push((layer, header, meta), (body, b.position()), out)
    }

    /// When a picture is shown, in ticks: a B-picture counts its seconds from the reference frame
    /// before it, any other from the last picture that isn't one.
    fn time(&mut self, h: &Header, layer: &Layer) -> i64 {
        let seconds = i64::from(h.seconds);
        let second = if h.kind == PictureType::B {
            self.clock.before + seconds
        } else {
            self.clock.before = self.clock.last;
            self.clock.last += seconds;
            self.clock.last
        };
        second * i64::from(layer.sequence.ticks) + i64::from(h.ticks)
    }
}

/// Where the next start code, `00 00 01`, is from `from` on.
fn find_start(data: &[u8], from: usize) -> Option<usize> {
    let mut at = from + 2;
    // The third byte of a start code is 1 and the two before it 0: where the byte here is over 1, no
    // start code holds it.
    while let Some(&b) = data.get(at) {
        match b {
            1 if data.get(at - 2..at) == Some(&[0, 0]) => return Some(at - 2),
            0 => at += 1,
            _ => at += if b == 1 { 1 } else { 3 },
        }
    }
    None
}
