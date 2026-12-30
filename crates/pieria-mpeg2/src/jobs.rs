//! A stream's pictures for a GPU's decoder, as plain values: [`Stream`] reads the stream as
//! [`Decoder`] does, with its headers, its pairing of field pictures, its choice of reference
//! frames and its order out, and in place of decoding says what the GPU must do: decode a picture
//! into a slot ([`Job`]), or put a slot's frame out.
//!
//! A GPU's decoder is given more than the stream may hold: every picture covers each of its
//! macroblock rows, and names a frame for each reference its coding type has. What the stream
//! lacks is made up ([`crate::filler`]), as [`Decoder`] conceals it. A reader made with
//! [`Stream::checked`] also reads every slice through first ([`crate::through`]), and makes up what
//! damage hides, so a driver gets no macroblock that can't be read.

use pieria_core::{Error, Limits};

use crate::decoder::Decoder;
use crate::filler::Shows;
use crate::frame::Params;
use crate::headers::{ChromaFormat, Coding, PictureType, Sequence, Structure};
use crate::output::{Frame, Stats};
use crate::picture::Pending;
use crate::through::alone;

mod check;
mod layout;

#[doc(hidden)]
pub use check::whole;
use layout::{Layout, Read, read};

/// The slots a stream's frames take: two reference frames, and the one being decoded.
pub const SLOTS: u8 = 3;

/// One picture to decode: a frame, or one field of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The sequence it belongs to: 4:2:0.
    pub sequence: Sequence,
    /// Whether it is the first picture of a sequence of another size or format, which refers to
    /// no frame before it.
    pub starts: bool,
    /// The slot its frame is in, below [`SLOTS`].
    pub slot: u8,
    /// Its coding type.
    pub kind: PictureType,
    /// Its picture coding extension, with only values H.262 allows in the `f_code`s it uses.
    pub coding: Coding,
    /// Whether it is the second field of its frame, whose first field the slot holds.
    pub second_field: bool,
    /// The weighting matrices, each in the zigzag order a stream sends them in: intra and
    /// non-intra luminance, intra and non-intra chrominance.
    pub matrices: [[u8; 64]; 4],
    /// The slot of the earlier reference frame: in a P-picture and a B-picture always. A P-picture
    /// that is its frame's second field, with no frame before, has its own; a B-picture whose
    /// earlier frame is missing, its later one.
    pub forward: Option<u8>,
    /// The slot of the later reference frame: in a B-picture always.
    pub backward: Option<u8>,
    /// Its slices from the top left, together covering each macroblock row from its left edge, and
    /// from a reader made with [`Stream::checked`] each of the picture's macroblocks once.
    pub slices: Vec<Slice>,
    /// The slices' bytes, each after its start code.
    pub data: Vec<u8>,
}

/// One of a picture's slices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slice {
    /// Where its start code is in [`Job::data`].
    pub offset: u32,
    /// Its length in bytes, its start code among them.
    pub size: u32,
    /// How many bits after its start code its first macroblock starts.
    pub header_bits: u32,
    /// The macroblock row it is in, in its frame or field.
    pub row: u32,
    /// The column of its first macroblock.
    pub column: u32,
    /// Its `quantiser_scale_code`, 1 to 31.
    pub scale_code: u8,
    /// Its `intra_slice`.
    pub intra: bool,
}

/// What a GPU's decoder must do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Decode a picture.
    Decode(Box<Job>),
    /// Put out the frame in a slot, the next in display order, before anything is decoded into
    /// that slot again.
    Output {
        /// The slot.
        slot: u8,
        /// The frame's number among those put out, from 0.
        order: i32,
        /// The tag of the bytes its first picture's header came in ([`Stream::set_tag`]).
        tag: Option<u64>,
    },
}

/// The steps a stream has come to, on their way out.
#[derive(Debug, Default)]
pub(crate) struct Jobs {
    steps: Vec<Step>,
    /// Whether the next picture is the first of a sequence of another size or format.
    starts: bool,
    shown: i32,
    /// Whether slices are read through before they are handed on.
    checked: bool,
}

impl Jobs {
    /// Takes on a sequence of another size or format than the one before, `s`: 4:2:0 alone.
    pub(crate) fn start(&mut self, s: &Sequence, limits: &Limits, at: u64) -> Result<(), Error> {
        if s.chroma != ChromaFormat::Yuv420 {
            return Err(Error::Unsupported {
                at,
                what: "MPEG-2 video in other than 4:2:0",
            });
        }
        let luma = u64::from(s.coded_width()) * u64::from(s.coded_height());
        limits.allocation(luma + luma / 2, at)?;
        self.starts = true;
        Ok(())
    }

    /// Says to put `frame` out.
    pub(crate) fn output(&mut self, frame: &Frame) {
        self.steps.push(Step::Output {
            slot: frame.planes.slot,
            order: self.shown,
            tag: frame.meta.tag,
        });
        self.shown = self.shown.saturating_add(1);
    }
}

/// Reads an MPEG-2 video elementary stream for a GPU's decoder: give it the stream's bytes in
/// pieces of any size, and it adds the steps they allow.
#[derive(Debug)]
pub struct Stream(Decoder);

impl Stream {
    /// A reader at a stream's start, within `limits`.
    pub fn new(limits: &Limits) -> Self {
        let mut decoder = Decoder::new(*limits);
        decoder.jobs = Some(Jobs::default());
        Self(decoder)
    }

    /// The same, for a decoder that must be given nothing damaged: each slice is read through as far
    /// as its macroblocks follow H.262, and what it doesn't cover from there on is made up. That
    /// takes the time to read every coefficient's code.
    pub fn checked(limits: &Limits) -> Self {
        let mut decoder = Decoder::new(*limits);
        decoder.jobs = Some(Jobs {
            checked: true,
            ..Jobs::default()
        });
        Self(decoder)
    }

    /// Takes the stream's next bytes. Fails where [`Decoder::push`] does, and on video in other
    /// than 4:2:0.
    pub fn push(&mut self, data: &[u8], steps: &mut Vec<Step>) -> Result<(), Error> {
        let result = self.0.push(data, &mut |_| {});
        self.take(steps);
        result
    }

    /// Ends the stream, adding the steps left.
    pub fn finish(&mut self, steps: &mut Vec<Step>) -> Result<(), Error> {
        let result = self.0.finish(&mut |_| {});
        self.take(steps);
        result
    }

    fn take(&mut self, steps: &mut Vec<Step>) {
        if let Some(jobs) = &mut self.0.jobs {
            steps.append(&mut jobs.steps);
        }
    }

    /// What the stream held so far, as [`Decoder::stats`] counts it, but for what only decoding
    /// finds: of the damaged slices and concealed macroblocks, those made up here, whole or in part.
    pub fn stats(&self) -> Stats {
        self.0.stats()
    }

    /// Tags the bytes that follow, as [`Decoder::set_tag`] does.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.0.set_tag(tag);
    }
}

/// Whether the `f_code`s a picture of `kind` uses are ones H.262 allows (Table 7-8).
fn vectors_read(kind: PictureType, coding: &Coding) -> bool {
    let used = match kind {
        PictureType::I if !coding.concealment_motion_vectors => 0,
        PictureType::I | PictureType::P => 1,
        PictureType::B => 2,
    };
    coding
        .f_code
        .iter()
        .take(used)
        .flatten()
        .all(|f| (1..=9).contains(f))
}

impl Decoder {
    /// Hands on the picture `pending`, its slices in `data`, to be decoded into `slot`; gives how
    /// many of its macroblocks were made up.
    pub(crate) fn job(
        &mut self,
        pending: &Pending,
        coding: Coding,
        (second, slot): (bool, u8),
        data: &[u8],
    ) -> u32 {
        // A picture whose vectors can't be read is made up whole.
        let (coding, slices) = if vectors_read(pending.kind, &coding) {
            (coding, pending.slices.as_slice())
        } else {
            self.stats.damaged_slices += pending.slices.len() as u64;
            (made_up(pending.kind, coding.structure), [].as_slice())
        };
        let Some(s) = self.sequence else {
            return 0;
        };
        self.stats.pictures += 1;
        let params = Params {
            kind: pending.kind,
            coding,
            chroma: s.chroma,
            matrices: self.matrices,
            mb_width: s.coded_width() as usize / 16,
            mb_rows: s.mb_rows(coding.structure),
            second_field: second,
            extended_rows: s.height > 2800,
            mpeg1: None,
        };
        let checked = self.jobs.as_ref().is_some_and(|jobs| jobs.checked);
        let alone = alone(pending.kind, second, self.frames.last.is_some());
        let read = slices.iter().filter_map(|r| {
            let read = read(&params, r, data)?;
            if checked {
                read.through(&params, alone)
            } else {
                Some(read)
            }
        });
        let read: Vec<_> = read.collect();
        self.hand_on(
            (pending.kind, coding),
            (second, slot),
            &s,
            &read,
            slices.len(),
        )
    }

    /// Hands on the field of `kind` that never came, `coding` naming its parity, into `slot`, made
    /// up whole; gives how many macroblocks it has.
    pub(crate) fn conceal_field(&mut self, kind: PictureType, coding: Coding, slot: u8) -> u32 {
        let Some(s) = self.sequence else {
            return 0;
        };
        // The second field of an I-frame may be a P-picture, which can show the frame before.
        let kind = match kind {
            PictureType::I | PictureType::P => PictureType::P,
            PictureType::B => PictureType::B,
        };
        let coding = made_up(kind, coding.structure);
        self.hand_on((kind, coding), (true, slot), &s, &[], 0)
    }

    /// Hands on a picture whose slices are `read`, those that aren't in order left out, of the
    /// `count` it had; the rows they leave are made up.
    fn hand_on(
        &mut self,
        (kind, coding): (PictureType, Coding),
        (second_field, slot): (bool, u8),
        s: &Sequence,
        read: &[Read<'_>],
        count: usize,
    ) -> u32 {
        let last = self.frames.last.as_ref().map(|f| f.planes.slot);
        let previous = self.frames.previous.as_ref().map(|f| f.planes.slot);
        let (forward, backward, shows) = match kind {
            PictureType::I => (None, None, Shows::Grey),
            PictureType::P if last.is_none() => (Some(slot), None, Shows::Grey),
            PictureType::P => (last, None, Shows::Forward),
            PictureType::B if previous.is_none() => (last, last, Shows::Backward),
            PictureType::B => (previous, last, Shows::Forward),
        };
        let mut layout = Layout {
            kind,
            coding: &coding,
            shows,
            size: (s.coded_width() as usize / 16, s.mb_rows(coding.structure)),
            extended_rows: s.height > 2800,
            slices: Vec::new(),
            data: Vec::new(),
            filled: 0,
        };
        let kept = layout.lay_out(read);
        let Layout {
            slices,
            data,
            filled,
            ..
        } = layout;
        self.stats.damaged_slices += count.saturating_sub(kept) as u64;
        self.stats.concealed += u64::from(filled);
        if let Some(jobs) = &mut self.jobs {
            let matrices = if jobs.checked {
                self.matrices.without_zeros().as_sent()
            } else {
                self.matrices.as_sent()
            };
            jobs.steps.push(Step::Decode(Box::new(Job {
                sequence: *s,
                starts: std::mem::take(&mut jobs.starts),
                slot,
                kind,
                coding,
                second_field,
                matrices,
                forward,
                backward,
                slices,
                data,
            })));
        }
        filled
    }
}

/// The coding of a picture of `kind` and `structure` made up whole.
fn made_up(kind: PictureType, structure: Structure) -> Coding {
    let used = match kind {
        PictureType::I => 0,
        PictureType::P => 1,
        PictureType::B => 2,
    };
    let mut coding = Coding::concealing(structure);
    for f in coding.f_code.iter_mut().take(used) {
        *f = [1; 2];
    }
    coding
}

#[cfg(test)]
mod tests;
