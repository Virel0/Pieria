//! A decoded picture kept in a slot of the decoded picture buffer: its samples and motion,
//! shared with the pictures predicting from it, and what identifies it. A frame store holds a
//! frame decoded as one, or the fields of a frame decoded apart (PAFF), each a picture of its
//! own; [`View`] reads either as a frame or as one field (8.4.2.1).

use std::sync::Arc;

use pieria_headers::h264::Structure;

use crate::frame::Frame;
use crate::output::Crop;
use crate::sample::Kept;

/// What a frame store's samples were decoded as.
#[derive(Debug, Clone)]
pub(crate) enum Samples {
    /// A frame.
    Frame(Arc<Frame>),
    /// Its top and bottom fields, each a picture of half the frame's height, one of them
    /// missing until it is decoded (or for good, in an unpaired field).
    Fields([Option<Arc<Frame>>; 2]),
}

/// A picture in a slot.
#[derive(Debug, Clone)]
pub(crate) struct Stored {
    /// Its samples and motion, published as they are decoded.
    pub(crate) samples: Samples,
    /// A number no other frame store of the stream has, so references to it can be told apart
    /// from references to others: the deblocking filter and temporal direct prediction compare
    /// pictures, not reference indices (8.7.2.1, 8.4.1.2.3). Both fields of a frame share it.
    pub(crate) id: i32,
    /// `TopFieldOrderCnt` and `BottomFieldOrderCnt`, as later pictures see them; a field
    /// stored alone has its own count in both.
    pub(crate) pocs: [i32; 2],
    /// The part of it put out.
    pub(crate) crop: Crop,
}

/// Which pictures a reference names, as one number: its frame store's [`Stored::id`] and
/// whether it is the frame or one of its fields. −1 names none.
pub(crate) fn key(id: i32, structure: Structure) -> i32 {
    id.wrapping_mul(4).wrapping_add(match structure {
        Structure::Frame => 0,
        Structure::Top => 1,
        Structure::Bottom => 2,
    })
}

impl Stored {
    /// A frame decoded as one.
    pub(crate) fn frame(frame: Arc<Frame>, id: i32, pocs: [i32; 2], crop: Crop) -> Self {
        Self {
            samples: Samples::Frame(frame),
            id,
            pocs,
            crop,
        }
    }

    /// The frame or field `structure` of it.
    pub(crate) fn view(&self, structure: Structure) -> View<'_> {
        match (&self.samples, structure) {
            (Samples::Frame(f), Structure::Frame) => View::Whole(f),
            (Samples::Frame(f), Structure::Top) => View::Lines(f, false),
            (Samples::Frame(f), Structure::Bottom) => View::Lines(f, true),
            (Samples::Fields(fields), s) => {
                // A field that isn't there, as in an unpaired field or a damaged stream, reads
                // as the other one.
                let [top, bottom] = fields.each_ref().map(Option::as_deref);
                let (Some(top), Some(bottom)) = (top.or(bottom), bottom.or(top)) else {
                    return View::Missing;
                };
                match s {
                    Structure::Frame => View::Woven(top, bottom),
                    Structure::Top => View::Whole(top),
                    Structure::Bottom => View::Whole(bottom),
                }
            }
        }
    }

    /// `PicOrderCnt()` of the frame or field `structure` of it (8-1).
    pub(crate) fn poc(&self, structure: Structure) -> i32 {
        let [top, bottom] = self.pocs;
        match structure {
            Structure::Frame => top.min(bottom),
            Structure::Top => top,
            Structure::Bottom => bottom,
        }
    }

    /// Its field `bottom` (or the other, where that one isn't there) if it was decoded as
    /// fields; None for a frame.
    pub(crate) fn field(&self, bottom: bool) -> Option<&Frame> {
        let Samples::Fields([top, low]) = &self.samples else {
            return None;
        };
        let (want, other) = if bottom { (low, top) } else { (top, low) };
        want.as_deref().or(other.as_deref())
    }

    /// Whether every field it holds has both fields there: a frame, or a field pair.
    pub(crate) fn whole(&self) -> bool {
        match &self.samples {
            Samples::Frame(_) => true,
            Samples::Fields([top, bottom]) => top.is_some() && bottom.is_some(),
        }
    }

    /// Whether a picture it holds is the one at `place` of decoding order.
    pub(crate) fn holds(&self, place: u64) -> bool {
        match &self.samples {
            Samples::Frame(f) => f.is_at(place),
            Samples::Fields(fields) => fields.iter().flatten().any(|f| f.is_at(place)),
        }
    }

    /// Whether every picture it holds is begun ([`Frame::begun`]).
    pub(crate) fn begun(&self) -> bool {
        match &self.samples {
            Samples::Frame(f) => f.begun(),
            Samples::Fields(fields) => fields.iter().flatten().all(|f| f.begun()),
        }
    }

    /// Whether every picture it holds is published.
    pub(crate) fn finished(&self) -> bool {
        match &self.samples {
            Samples::Frame(f) => f.finished(),
            Samples::Fields(fields) => fields.iter().flatten().all(|f| f.finished()),
        }
    }

    /// Waits until every picture it holds is published.
    pub(crate) fn wait_all(&self) {
        match &self.samples {
            Samples::Frame(f) => f.wait_all(),
            Samples::Fields(fields) => fields.iter().flatten().for_each(|f| f.wait_all()),
        }
    }
}

/// A reference picture's samples as one picture reads them: a frame or a field.
#[derive(Debug, Clone, Copy)]
pub(crate) enum View<'a> {
    /// A frame decoded as one, or a field decoded as one.
    Whole(&'a Frame),
    /// The top (false) or bottom (true) field of a frame decoded as one: every other line.
    Lines(&'a Frame, bool),
    /// A frame whose fields, top then bottom, were decoded apart: their lines in turn.
    Woven(&'a Frame, &'a Frame),
    /// Nothing decoded: reads as empty.
    Missing,
}

impl<'a> View<'a> {
    /// The luma width and height in samples.
    pub(crate) fn size(&self) -> (usize, usize) {
        match self {
            Self::Whole(f) => (f.width(), f.height()),
            Self::Lines(f, _) => (f.width(), f.height() / 2),
            Self::Woven(t, _) => (t.width(), t.height() * 2),
            Self::Missing => (0, 0),
        }
    }

    /// Bits per sample.
    pub(crate) fn bits(&self) -> u32 {
        match self {
            Self::Whole(f) | Self::Lines(f, _) | Self::Woven(f, _) => f.bits,
            Self::Missing => 8,
        }
    }

    /// Waits until luma line `y` (past the bottom for all of it) and every line above it are
    /// final.
    pub(crate) fn wait_line(&self, y: usize) {
        match self {
            Self::Whole(f) => f.wait(y / 16 + 1),
            Self::Lines(f, bottom) => f.wait((2 * y + usize::from(*bottom)) / 16 + 1),
            Self::Woven(t, b) => {
                t.wait(y / 32 + 1);
                b.wait(y / 32 + 1);
            }
            Self::Missing => {}
        }
    }

    /// Waits until the whole picture is final.
    pub(crate) fn wait_all(&self) {
        match self {
            Self::Whole(f) | Self::Lines(f, _) => f.wait_all(),
            Self::Woven(t, b) => {
                t.wait_all();
                b.wait_all();
            }
            Self::Missing => {}
        }
    }

    /// Luma line `y`; empty where it isn't there.
    pub(crate) fn luma<S: Kept>(&self, y: usize) -> &'a [S] {
        match self {
            Self::Whole(f) => f.luma(y),
            Self::Lines(f, bottom) => f.luma(2 * y + usize::from(*bottom)),
            Self::Woven(t, b) => if y.is_multiple_of(2) { t } else { b }.luma(y / 2),
            Self::Missing => &[],
        }
    }

    /// Line `y` of chroma component `comp` (0 for Cb, 1 for Cr).
    pub(crate) fn chroma<S: Kept>(&self, comp: usize, y: usize) -> &'a [S] {
        match self {
            Self::Whole(f) => f.chroma(comp, y),
            Self::Lines(f, bottom) => f.chroma(comp, 2 * y + usize::from(*bottom)),
            Self::Woven(t, b) => if y.is_multiple_of(2) { t } else { b }.chroma(comp, y / 2),
            Self::Missing => &[],
        }
    }
}
