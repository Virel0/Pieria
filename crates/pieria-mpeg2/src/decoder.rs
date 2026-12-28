//! The decoder's front: the stream split at its start codes (H.262 6.2.1), each header read as
//! it comes, and a picture's slices gathered until the picture ends.

use pieria_core::{Error, Limits};

use crate::bits::Bits;
use crate::headers::{self, Matrices, Sequence};
use crate::jobs::{Jobs, SLOTS};
use crate::output::{Picture, Stats};
use crate::picture::{Frames, Pending, SliceRef};
use crate::threaded::Workers;

/// Start code values (Table 6-1).
const PICTURE: u8 = 0x00;
const LAST_SLICE: u8 = 0xAF;
const SEQUENCE_HEADER: u8 = 0xB3;
const EXTENSION: u8 = 0xB5;
const SEQUENCE_END: u8 = 0xB7;
const GROUP: u8 = 0xB8;

/// Extension identifiers (Table 6-2).
const SEQUENCE_EXTENSION: u8 = 1;
const DISPLAY_EXTENSION: u8 = 2;
const QUANT_MATRIX_EXTENSION: u8 = 3;
const SCALABLE_EXTENSION: u8 = 5;
const CODING_EXTENSION: u8 = 8;

/// Decodes an MPEG-2 video elementary stream to frames in display order.
///
/// Feed it the stream's bytes in pieces of any size with [`Decoder::push`], then call
/// [`Decoder::finish`]; each frame comes out through the callback as soon as it can, or with worker
/// threads ([`crate::decode_threaded`]) while the picture after it decodes, in
/// display order (6.1.1.11). See the crate's documentation for what it decodes.
#[derive(Debug)]
pub struct Decoder {
    pub(crate) limits: Limits,
    /// Bytes of the stream not yet done with: from the start code of the unit being read.
    buffer: Vec<u8>,
    /// Where `buffer` starts in the stream.
    base: u64,
    /// How far `buffer` has been searched for the next start code.
    searched: usize,
    /// Where in `buffer` the first unit not yet handled starts.
    cursor: usize,
    /// The sequence in force, once its sequence extension has come.
    pub(crate) sequence: Option<Sequence>,
    /// A sequence header waiting for its sequence extension.
    header: Option<(Sequence, Matrices)>,
    /// Whether pictures were passed over before the first sequence header.
    headless: bool,
    pub(crate) matrices: Matrices,
    /// The picture being gathered.
    pub(crate) pending: Option<Pending>,
    /// A group of pictures header's `closed_gop` and `broken_link`, for the next I-frame.
    pub(crate) group: Option<(bool, bool)>,
    pub(crate) frames: Frames,
    pub(crate) stats: Stats,
    tags: Tags,
    pub(crate) workers: Option<Workers>,
    /// Where pictures are handed on rather than decoded ([`crate::jobs::Stream`]).
    pub(crate) jobs: Option<Jobs>,
}

/// The tags of the bytes pushed last ([`Decoder::set_tag`]).
#[derive(Debug, Clone, Copy, Default)]
struct Tags {
    next: Option<u64>,
    /// Where in the stream the last push's bytes start, its tag, and that of the push before: a
    /// header may be read only once the bytes after it come.
    from: u64,
    last: Option<u64>,
    before: Option<u64>,
}

impl Decoder {
    /// A decoder that works on the calling thread alone, within `limits`.
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            buffer: Vec::new(),
            base: 0,
            searched: 0,
            cursor: 0,
            sequence: None,
            header: None,
            headless: false,
            matrices: Matrices::default(),
            pending: None,
            group: None,
            frames: Frames::default(),
            stats: Stats::default(),
            tags: Tags::default(),
            workers: None,
            jobs: None,
        }
    }

    /// The sequence being decoded, once its headers have come.
    pub fn sequence(&self) -> Option<&Sequence> {
        self.sequence.as_ref()
    }

    /// What the decoder has done so far.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Tags the bytes pushed from now on with `tag`, such as the place of the frame of a file
    /// they came from: the frames whose first picture header they hold carry it when given out.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tags.next = tag;
    }

    /// Decodes `data`, the stream's next bytes, giving `out` each frame that is ready. Fails on
    /// a stream it can't go on with: a scalable one, a sequence past the
    /// limits, a header out of shape. Damage within slices isn't an error: the macroblocks it
    /// hides are concealed and counted.
    pub fn push(&mut self, data: &[u8], out: &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error> {
        if self.buffer.len().saturating_add(data.len()) as u64 > self.limits.max_allocation {
            return Err(Error::TooLarge {
                at: self.base,
                limit: pieria_core::Limit::Allocation,
            });
        }
        self.tags = Tags {
            next: self.tags.next,
            from: self.base + self.buffer.len() as u64,
            last: self.tags.next,
            before: self.tags.last,
        };
        self.buffer.extend_from_slice(data);
        let pushed = self.units(false, out);
        if pushed.is_err() {
            self.release(out);
        }
        pushed
    }

    /// Decodes what is left of the stream and gives `out` the last frames.
    pub fn finish(&mut self, out: &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error> {
        let ended = self.end(out);
        self.release(out);
        ended
    }

    fn end(&mut self, out: &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error> {
        self.units(true, out)?;
        self.end_picture(out)?;
        if self.headless && self.sequence.is_none() {
            return Err(Error::Unsupported {
                at: 0,
                what: "MPEG-2 pictures without a sequence header",
            });
        }
        self.flush(out)
    }

    /// Handles every whole unit in the buffer; at the stream's `end`, the last one too.
    fn units(&mut self, end: bool, out: &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error> {
        let mut start = match find_start(&self.buffer, self.cursor) {
            Some(s) => s,
            None => {
                // Nothing before a start code belongs to a unit: keep only what could begin one.
                let keep = self.buffer.len().saturating_sub(self.cursor).min(2);
                self.cursor = self.buffer.len() - keep;
                self.tidy();
                return Ok(());
            }
        };
        loop {
            let from = self.searched.max(start + 3);
            let next = match find_start(&self.buffer, from) {
                Some(n) => n,
                None if end => self.buffer.len(),
                None => {
                    self.searched = self.buffer.len().saturating_sub(2).max(start + 3);
                    break;
                }
            };
            self.searched = 0;
            if start + 4 <= next {
                self.unit(start, next, out)?;
            }
            start = next;
            if start >= self.buffer.len() {
                break;
            }
        }
        self.cursor = start;
        self.tidy();
        Ok(())
    }

    /// Drops what is before the next unit from the buffer, or before the slices of the picture
    /// being gathered: a stream pushed a picture at a time always has one.
    fn tidy(&mut self) {
        let slices = self.pending.as_mut().map(|p| &mut p.slices);
        let slices = slices.filter(|s| !s.is_empty());
        let Some(slices) = slices else {
            return self.drain(self.cursor);
        };
        let n = slices.first().map_or(0, |s| s.start).min(self.cursor);
        for s in slices {
            s.start -= n;
            s.end -= n;
        }
        self.drain(n);
    }

    /// Drops the buffer's first `n` bytes.
    fn drain(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        let n = n.min(self.buffer.len());
        self.buffer.drain(..n);
        self.base += n as u64;
        self.searched = self.searched.saturating_sub(n);
        self.cursor = self.cursor.saturating_sub(n);
    }

    /// Handles the unit whose start code is at `start` and which ends at `end`.
    fn unit(
        &mut self,
        start: usize,
        end: usize,
        out: &mut dyn FnMut(&Picture<'_>),
    ) -> Result<(), Error> {
        let at = self.base + start as u64;
        let code = self.buffer.get(start + 3).copied().unwrap_or(0xFF);
        match code {
            1..=LAST_SLICE => return self.slice(code, start, end, at),
            EXTENSION => return self.extension(start + 4, end, at, out),
            0xB2 => return Ok(()), // user data
            _ => {}
        }
        self.end_picture(out)?;
        if matches!(code, GROUP | PICTURE) {
            self.mpeg1_sequence(at, out)?;
        }
        let body = self.buffer.get(start + 4..end).unwrap_or_default();
        match code {
            SEQUENCE_HEADER => self.header = Some(headers::sequence_header(body, at)?),
            GROUP => self.group = Some(headers::group_header(body, at)?),
            PICTURE => {
                let Some(sequence) = &self.sequence else {
                    // A recording may start part way through a group of pictures: decoding
                    // starts at the first sequence header.
                    self.headless = true;
                    return Ok(());
                };
                let (temporal_reference, kind) = headers::picture_header(body, at)?;
                let tag = if at < self.tags.from {
                    self.tags.before
                } else {
                    self.tags.last
                };
                let mut pending = Pending::new(temporal_reference, kind, tag);
                if sequence.mpeg1 {
                    let (coding, full_pel) = headers::mpeg1_coding(body, kind, at)?;
                    (pending.coding, pending.mpeg1) = (Some(coding), Some(full_pel));
                }
                self.pending = Some(pending);
            }
            SEQUENCE_END => self.flush(out)?,
            _ => {}
        }
        Ok(())
    }

    /// Notes a slice of the picture being gathered. A picture has at most one slice for each
    /// of its frame's macroblocks (6.1.2: every slice holds one at least), so slices past that
    /// are damage and dropped, and counted; the count is also held within `Limits`.
    fn slice(&mut self, code: u8, start: usize, end: usize, at: u64) -> Result<(), Error> {
        let cap = self.sequence.map_or(0, |s| {
            (s.coded_width() as usize / 16).saturating_mul(s.coded_height() as usize / 16)
        });
        let Some(p) = &mut self.pending else {
            return Ok(());
        };
        if p.slices.len() >= cap {
            self.stats.damaged_slices += 1;
            return Ok(());
        }
        self.limits.elements(p.slices.len() as u64 + 1, at)?;
        p.slices.push(SliceRef {
            code,
            start: start + 4,
            end,
        });
        Ok(())
    }

    /// Handles an extension: the sequence's, its display's, and a picture's coding and quant
    /// matrix extensions; any other is passed over.
    fn extension(
        &mut self,
        start: usize,
        end: usize,
        at: u64,
        out: &mut dyn FnMut(&Picture<'_>),
    ) -> Result<(), Error> {
        let body = self.buffer.get(start..end).unwrap_or_default();
        let mut b = Bits::new(body);
        let id = b.read(4) as u8;
        if self.sequence.is_some_and(|s| s.mpeg1) && id != SEQUENCE_EXTENSION {
            // MPEG-1 pictures have none: this is MPEG-2, whose sequence extension was lost.
            if id == CODING_EXTENSION {
                return Err(headers::invalid(
                    at,
                    "an MPEG-2 sequence without its extension",
                ));
            }
            return Ok(());
        }
        match id {
            SEQUENCE_EXTENSION => {
                if let Some((mut s, m)) = self.header.take() {
                    headers::sequence_extension(&mut b, &mut s, at)?;
                    self.matrices = m;
                    self.start_sequence(s, at, out)?;
                }
            }
            DISPLAY_EXTENSION => {
                if let Some(s) = &mut self.sequence {
                    headers::display_extension(&mut b, s, at)?;
                }
            }
            SCALABLE_EXTENSION => {
                return Err(Error::Unsupported {
                    at,
                    what: "scalable MPEG-2 video",
                });
            }
            CODING_EXTENSION => {
                if let Some(p) = &mut self.pending {
                    p.coding = Some(headers::coding_extension(&mut b, at)?);
                }
            }
            QUANT_MATRIX_EXTENSION => {
                headers::quant_matrix_extension(&mut b, &mut self.matrices, at)?
            }
            _ => {}
        }
        Ok(())
    }

    /// Takes on the sequence header a group or picture came right after, as MPEG-1 video's: H.262
    /// has a sequence extension follow it (6.2.2). An MPEG-2 stream doesn't go on as MPEG-1.
    fn mpeg1_sequence(&mut self, at: u64, out: &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error> {
        let Some((s, matrices)) = self.header.take() else {
            return Ok(());
        };
        if self.jobs.is_some() || self.sequence.is_some_and(|s| !s.mpeg1) {
            return Err(Error::Unsupported {
                at,
                what: "MPEG-1 video on a GPU, or in an MPEG-2 stream",
            });
        }
        self.matrices = matrices;
        self.start_sequence(Sequence { mpeg1: true, ..s }, at, out)
    }

    /// Takes on a sequence whose headers have all come; one of another size or format ends the
    /// one before, its frames given out and its references dropped.
    fn start_sequence(
        &mut self,
        s: Sequence,
        at: u64,
        out: &mut dyn FnMut(&Picture<'_>),
    ) -> Result<(), Error> {
        let same = self.sequence.is_some_and(|old| {
            (
                old.width,
                old.height,
                old.chroma,
                old.progressive,
                old.mpeg1,
            ) == (s.width, s.height, s.chroma, s.progressive, s.mpeg1)
        });
        if !same {
            // The old sequence's frames go out while it is still the one they belong to.
            self.flush(out)?;
            self.frames.reset();
            match &mut self.jobs {
                Some(jobs) => {
                    jobs.start(&s, &self.limits, at)?;
                    self.frames.slots(SLOTS);
                }
                None => self.frames.size(&s, &self.limits, at)?,
            }
        }
        // A repeated sequence header keeps any display extension of the first until its own.
        self.sequence = Some(s);
        Ok(())
    }

    /// Decodes the picture being gathered, if there is one.
    fn end_picture(&mut self, out: &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error> {
        let Some(pending) = self.pending.take() else {
            return Ok(());
        };
        let data = std::mem::take(&mut self.buffer);
        let result = self.picture(&pending, &data, out);
        self.buffer = data;
        result
    }

    /// Ends the sequence: a frame left half done is finished and the last reference frame
    /// given out.
    fn flush(&mut self, out: &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error> {
        self.end_picture(out)?;
        self.finish_building(out)?;
        if let (Some(last), Some(s)) = (self.frames.last.take(), &self.sequence) {
            let s = *s;
            self.give(&s, &last, out);
            self.frames.recycle(last.planes);
        }
        if let Some(previous) = self.frames.previous.take() {
            self.frames.recycle(previous.planes);
        }
        Ok(())
    }
}

/// Where the next start code prefix (`00 00 01`) at or after `from` begins. Eight bytes at a
/// time are passed over where none of them is zero: a prefix's zeros, two in a row, can't
/// straddle such a word without one of them inside it.
pub(crate) fn find_start(data: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    loop {
        while let Some(word) = data.get(i..).and_then(<[u8]>::first_chunk::<8>) {
            let w = u64::from_ne_bytes(*word);
            if w.wrapping_sub(0x0101_0101_0101_0101) & !w & 0x8080_8080_8080_8080 != 0 {
                break;
            }
            i += 8;
        }
        let rest = data.get(i + 2..)?;
        let one = i + 2 + rest.iter().position(|&b| b == 1)?;
        if data.get(one - 2..one) == Some(&[0, 0]) {
            return Some(one - 2);
        }
        i = one - 1;
    }
}
