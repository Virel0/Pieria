//! Decoding a picture: pairing field pictures into frames (6.1.1.4.1), choosing the reference
//! frames (7.6.2), decoding its macroblock rows, concealing what they missed, and putting the
//! finished frames out in display order (6.1.1.11).

use std::sync::Arc;

use pieria_core::{Error, Limits};

use crate::conceal::conceal;
use crate::decoder::Decoder;
use crate::frame::{Params, Planes, RowInfo};
use crate::headers::{ChromaFormat, Coding, PictureType, Sequence, Structure};
use crate::output::{Frame, Meta, Picture};

/// A slice of the picture being gathered: its start code's value and where its bytes are in
/// the decoder's buffer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SliceRef {
    pub(crate) code: u8,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

impl SliceRef {
    /// The macroblock row it is in, its bytes in `data`; `extended_rows` where slices carry
    /// `slice_vertical_position_extension`, their first three bits (6.3.16).
    pub(crate) fn row(&self, data: &[u8], extended_rows: bool) -> usize {
        let row = usize::from(self.code).saturating_sub(1);
        if !extended_rows {
            return row;
        }
        row + (usize::from(data.get(self.start).copied().unwrap_or(0) >> 5) << 7)
    }
}

/// A picture whose slices are being gathered.
#[derive(Debug, Clone)]
pub(crate) struct Pending {
    pub(crate) temporal_reference: u16,
    pub(crate) kind: PictureType,
    pub(crate) tag: Option<u64>,
    pub(crate) coding: Option<Coding>,
    /// [`Params::mpeg1`].
    pub(crate) mpeg1: Option<[bool; 2]>,
    pub(crate) slices: Vec<SliceRef>,
}

impl Pending {
    pub(crate) fn new(temporal_reference: u16, kind: PictureType, tag: Option<u64>) -> Self {
        Self {
            temporal_reference,
            kind,
            tag,
            coding: None,
            mpeg1: None,
            slices: Vec::new(),
        }
    }
}

/// A frame whose first field picture has been decoded (or passed over, without planes).
#[derive(Debug)]
pub(crate) struct Building {
    planes: Option<Planes>,
    meta: Meta,
    parity: usize,
    /// Passed over for a group of pictures header's `broken_link`.
    broken_link: bool,
}

/// The frames the decoder holds.
#[derive(Debug, Default)]
pub(crate) struct Frames {
    /// The latest reference frame, not yet given out.
    pub(crate) last: Option<Frame>,
    /// The reference frame before it, already given out.
    pub(crate) previous: Option<Frame>,
    pub(crate) building: Option<Building>,
    /// The `closed_gop` and `broken_link` that apply to the B-frames being decoded, those right
    /// after the first I-frame after a group of pictures header.
    leading: Option<(bool, bool)>,
    /// With worker threads, the frames finished and not yet given out, each with its sequence:
    /// they go out while the next picture's rows decode.
    ready: Vec<(Sequence, Frame)>,
    /// Planes no frame holds, for reuse.
    spare: Vec<Planes>,
    /// The coded frame size and chroma format.
    shape: Option<(usize, usize, ChromaFormat)>,
    /// What decoding each macroblock row of the current picture found.
    pub(crate) rows: Vec<RowInfo>,
}

/// The most planes kept for reuse.
const SPARE: usize = 4;

impl Frames {
    /// Drops every frame and every frame being built.
    pub(crate) fn reset(&mut self) {
        self.last = None;
        self.previous = None;
        self.building = None;
        self.leading = None;
    }

    /// Takes on the frame size of `s`, after checking a frame of it is within `limits`.
    pub(crate) fn size(&mut self, s: &Sequence, limits: &Limits, at: u64) -> Result<(), Error> {
        let (w, h) = (s.coded_width() as usize, s.coded_height() as usize);
        // One frame's planes, to see they're within the limits.
        let planes = Planes::new(w, h, s.chroma, limits).map_err(|_| Error::TooLarge {
            at,
            limit: pieria_core::Limit::Allocation,
        })?;
        self.spare.clear();
        self.spare.push(planes);
        self.shape = Some((w, h, s.chroma));
        Ok(())
    }

    /// Takes on `count` slots, in place of planes, for the frames of a sequence.
    pub(crate) fn slots(&mut self, count: u8) {
        self.spare = (0..count)
            .rev()
            .map(|slot| Planes {
                slot,
                ..Planes::default()
            })
            .collect();
    }

    /// Planes for a new frame, or with `slots` a slot.
    fn take(&mut self, limits: &Limits, slots: bool) -> Result<Planes, Error> {
        if slots {
            return self.spare.pop().ok_or(Error::Invalid {
                at: 0,
                what: "an MPEG-2 picture before its sequence, or a fourth frame at once",
            });
        }
        let (w, h, chroma) = self.shape.ok_or(Error::Invalid {
            at: 0,
            what: "an MPEG-2 picture before its sequence",
        })?;
        match self.spare.pop() {
            Some(p) if p.fits(w, h, chroma) => Ok(p),
            _ => Planes::new(w, h, chroma, limits),
        }
    }

    /// Keeps `planes` for reuse once no frame holds them.
    pub(crate) fn recycle(&mut self, planes: Arc<Planes>) {
        if let Ok(p) = Arc::try_unwrap(planes)
            && self.spare.len() < SPARE
        {
            self.spare.push(p);
        }
    }
}

/// Whether a field picture of `second` can complete a frame whose first field was `first`
/// (6.1.1.4.1).
fn pairs(first: PictureType, second: PictureType) -> bool {
    matches!(
        (first, second),
        (PictureType::I, PictureType::I | PictureType::P)
            | (PictureType::P, PictureType::P)
            | (PictureType::B, PictureType::B)
    )
}

impl Decoder {
    /// Decodes the picture `pending`, its slices in `data`.
    pub(crate) fn picture(
        &mut self,
        pending: &Pending,
        data: &[u8],
        out: &mut dyn FnMut(&Picture<'_>),
    ) -> Result<(), Error> {
        // A picture without its coding extension, or without a slice, decodes to nothing: it is
        // passed over rather than concealed whole.
        let Some(coding) = pending.coding.filter(|_| !pending.slices.is_empty()) else {
            self.stats.skipped += 1;
            return Ok(());
        };
        let field = coding.structure != Structure::Frame;
        // A progressive sequence holds frame pictures only (6.1.1.1); its frames' height is
        // whole macroblocks, not whole pairs of field macroblocks, so a field picture there
        // can't cover its frame.
        if field && self.sequence.is_some_and(|s| s.progressive) {
            self.stats.skipped += 1;
            return Ok(());
        }
        let second = field
            && self.frames.building.as_ref().is_some_and(|b| {
                b.parity != coding.structure.parity() && pairs(b.meta.kind, pending.kind)
            });
        if !second {
            self.finish_building(out)?;
            let meta = Meta {
                kind: pending.kind,
                temporal_reference: pending.temporal_reference,
                progressive_frame: coding.progressive_frame,
                top_field_first: if field {
                    coding.structure == Structure::Top
                } else {
                    coding.top_field_first
                },
                repeat_first_field: coding.repeat_first_field && !field,
                field_pictures: field,
                concealed: 0,
                tag: pending.tag,
            };
            let (decodable, broken_link) = self.decodable(pending.kind);
            let planes = if decodable {
                Some(self.frames.take(&self.limits, self.jobs.is_some())?)
            } else {
                None
            };
            self.frames.building = Some(Building {
                planes,
                meta,
                parity: coding.structure.parity(),
                broken_link,
            });
        }
        let Some(mut b) = self.frames.building.take() else {
            return Ok(());
        };
        if let Some(planes) = &mut b.planes {
            let concealed = self.decode(pending, coding, (second, planes), data, out)?;
            b.meta.concealed += concealed;
        } else if b.broken_link {
            self.stats.broken_link += 1;
        } else {
            self.stats.skipped += 1;
        }
        if field && !second {
            self.frames.building = Some(b);
            return Ok(());
        }
        self.complete(b, out);
        Ok(())
    }

    /// Whether a frame of `kind` can be decoded now, and whether it is left out for a group of
    /// pictures header's `broken_link`, keeping track of the B-frames those flags apply to.
    fn decodable(&mut self, kind: PictureType) -> (bool, bool) {
        let f = &mut self.frames;
        match kind {
            PictureType::I => {
                f.leading = self.group.take();
                (true, false)
            }
            PictureType::P => {
                f.leading = None;
                (f.last.is_some(), false)
            }
            PictureType::B => match f.leading {
                Some((_, true)) => (false, true),
                Some((true, false)) => (f.last.is_some(), false),
                _ => (f.last.is_some() && f.previous.is_some(), false),
            },
        }
    }

    /// Decodes one picture into `planes`, giving how many macroblocks were concealed; the frames
    /// ready go to `out` meanwhile.
    fn decode(
        &mut self,
        pending: &Pending,
        coding: Coding,
        (second, planes): (bool, &mut Planes),
        data: &[u8],
        out: &mut dyn FnMut(&Picture<'_>),
    ) -> Result<u32, Error> {
        let Some(s) = self.sequence else {
            return Ok(0);
        };
        if self.jobs.is_some() {
            return Ok(self.job(pending, coding, (second, planes.slot), data));
        }
        let mb_rows = s.mb_rows(coding.structure);
        let params = Params {
            kind: pending.kind,
            coding,
            chroma: s.chroma,
            matrices: self.matrices,
            mb_width: s.coded_width() as usize / 16,
            mb_rows,
            second_field: second,
            extended_rows: s.height > 2800 && !s.mpeg1,
            mpeg1: pending.mpeg1,
        };
        let mut rows = std::mem::take(&mut self.frames.rows);
        let ready = std::mem::take(&mut self.frames.ready);
        rows.resize_with(mb_rows, RowInfo::default);
        let f = &self.frames;
        let (forward, backward) = match pending.kind {
            PictureType::I => (None, None),
            PictureType::P => (f.last.as_ref(), None),
            PictureType::B => (f.previous.as_ref(), f.last.as_ref()),
        };
        let own = (pending.kind == PictureType::P && second).then(|| Arc::new(planes.clone()));
        let fallback = forward.or(f.last.as_ref()).map(|f| Arc::clone(&f.planes));
        let pic = crate::rows::Picture {
            params: &params,
            refs: [
                forward.map(|f| &f.planes),
                backward.map(|f| &f.planes),
                own.as_ref(),
            ],
            slices: &pending.slices,
            data,
        };
        let mut meanwhile = || {
            for (s, frame) in &ready {
                out(&Picture::new(s, frame));
            }
        };
        let workers = self.workers.as_mut().map(|w| (w, &mut meanwhile as _));
        crate::rows::rows(workers, &pic, planes, &mut rows)?;
        for (_, frame) in ready {
            self.frames.recycle(frame.planes);
        }
        self.stats.pictures += 1;
        self.stats.damaged_slices += rows.iter().map(|r| u64::from(r.errors)).sum::<u64>();
        let concealed = conceal(&params, planes, &rows, fallback.as_deref());
        self.stats.concealed += u64::from(concealed);
        self.frames.rows = rows;
        Ok(concealed)
    }

    /// Puts out a finished frame, or holds a reference frame until the next one comes.
    fn complete(&mut self, b: Building, out: &mut dyn FnMut(&Picture<'_>)) {
        let Some(planes) = b.planes else {
            return;
        };
        let frame = Frame {
            planes: Arc::new(planes),
            meta: b.meta,
        };
        let Some(s) = self.sequence else {
            return;
        };
        if b.meta.kind == PictureType::B {
            self.give(&s, &frame, out);
            self.frames.recycle(frame.planes);
            return;
        }
        if let Some(last) = self.frames.last.take() {
            self.give(&s, &last, out);
            if let Some(old) = self.frames.previous.replace(last) {
                self.frames.recycle(old.planes);
            }
        }
        self.frames.last = Some(frame);
    }

    /// Gives out `frame` of sequence `s`, with worker threads once the next picture's rows are with
    /// them ([`Decoder::release`]); or says to where pictures are handed on.
    pub(crate) fn give(&mut self, s: &Sequence, frame: &Frame, out: &mut dyn FnMut(&Picture<'_>)) {
        match &mut self.jobs {
            Some(jobs) => jobs.output(frame),
            None if self.workers.is_some() => self.frames.ready.push((*s, frame.clone())),
            None => out(&Picture::new(s, frame)),
        }
        self.stats.frames += 1;
    }

    /// Gives out the frames that waited for another picture, where none comes.
    pub(crate) fn release(&mut self, out: &mut dyn FnMut(&Picture<'_>)) {
        for (s, frame) in std::mem::take(&mut self.frames.ready) {
            out(&Picture::new(&s, &frame));
            self.frames.recycle(frame.planes);
        }
    }

    /// Completes a frame whose second field never came, its lines concealed.
    pub(crate) fn finish_building(
        &mut self,
        out: &mut dyn FnMut(&Picture<'_>),
    ) -> Result<(), Error> {
        let Some(mut b) = self.frames.building.take() else {
            return Ok(());
        };
        if let (Some(planes), Some(s)) = (&mut b.planes, self.sequence) {
            let structure = if b.parity == 0 {
                Structure::Bottom
            } else {
                Structure::Top
            };
            let coding = Coding::concealing(structure);
            let params = Params {
                kind: b.meta.kind,
                coding,
                chroma: s.chroma,
                matrices: self.matrices,
                mb_width: s.coded_width() as usize / 16,
                mb_rows: s.mb_rows(structure),
                second_field: false,
                extended_rows: false,
                mpeg1: None,
            };
            if self.jobs.is_some() {
                b.meta.concealed += self.conceal_field(b.meta.kind, coding, planes.slot);
                self.complete(b, out);
                return Ok(());
            }
            let from = match b.meta.kind {
                PictureType::B => self.frames.previous.as_ref().or(self.frames.last.as_ref()),
                _ => self.frames.last.as_ref(),
            }
            .map(|f| Arc::clone(&f.planes));
            let concealed = conceal(&params, planes, &[], from.as_deref());
            b.meta.concealed += concealed;
            self.stats.concealed += u64::from(concealed);
        }
        self.complete(b, out);
        Ok(())
    }
}
