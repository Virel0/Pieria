//! Frames in memory, and what decoding one picture's macroblock rows needs: the picture's
//! parameters, its reference frames, and where each row's samples go.

use pieria_core::{Error, Limits};

use crate::headers::{ChromaFormat, Coding, Matrices, PictureType, Structure};
use crate::predict::View;

/// A frame's three planes, each `width` samples a line, lines one after another.
#[derive(Debug, Clone, Default)]
pub(crate) struct Planes {
    pub(crate) data: [Vec<u8>; 3],
    pub(crate) width: [usize; 3],
    pub(crate) height: [usize; 3],
    /// For pictures handed on rather than decoded ([`crate::jobs`]), the slot the frame is in; it
    /// has no samples then.
    pub(crate) slot: u8,
}

impl Planes {
    /// Planes for coded frames `width` by `height` in `chroma`, filled with mid-grey, within
    /// `limits`.
    pub(crate) fn new(
        width: usize,
        height: usize,
        chroma: ChromaFormat,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let ch = match chroma {
            ChromaFormat::Yuv420 => height / 2,
            ChromaFormat::Yuv422 => height,
        };
        let sizes = [(width, height), (width / 2, ch), (width / 2, ch)];
        let mut p = Self::default();
        for (i, (w, h)) in sizes.into_iter().enumerate() {
            let bytes = limits.allocation((w as u64).saturating_mul(h as u64), 0)?;
            if let (Some(d), Some(pw), Some(ph)) =
                (p.data.get_mut(i), p.width.get_mut(i), p.height.get_mut(i))
            {
                *d = vec![128; bytes];
                *pw = w;
                *ph = h;
            }
        }
        Ok(p)
    }

    /// Plane `i` as a frame.
    pub(crate) fn view(&self, i: usize) -> View<'_> {
        View::frame(
            self.data.get(i).map(Vec::as_slice).unwrap_or_default(),
            self.width.get(i).copied().unwrap_or(0),
            self.height.get(i).copied().unwrap_or(0),
        )
    }

    /// Whether the planes have this shape.
    pub(crate) fn fits(&self, width: usize, height: usize, chroma: ChromaFormat) -> bool {
        let ch = match chroma {
            ChromaFormat::Yuv420 => height / 2,
            ChromaFormat::Yuv422 => height,
        };
        self.width == [width, width / 2, width / 2] && self.height == [height, ch, ch]
    }
}

/// What decoding a picture's rows needs to know about it.
#[derive(Debug, Clone)]
pub(crate) struct Params {
    pub(crate) kind: PictureType,
    pub(crate) coding: Coding,
    pub(crate) chroma: ChromaFormat,
    pub(crate) matrices: Matrices,
    /// Macroblocks in a row.
    pub(crate) mb_width: usize,
    /// Macroblock rows in the picture: a frame's, or a field's in a field picture.
    pub(crate) mb_rows: usize,
    /// Whether this is the second field of its frame.
    pub(crate) second_field: bool,
    /// Whether slices carry `slice_vertical_position_extension` (frames over 2800 lines).
    pub(crate) extended_rows: bool,
    /// For MPEG-1 video, whether its forward and backward vectors are in whole samples.
    pub(crate) mpeg1: Option<[bool; 2]>,
}

impl Params {
    /// Whether the picture is a frame picture.
    pub(crate) fn frame(&self) -> bool {
        self.coding.structure == Structure::Frame
    }

    /// Chroma lines in a macroblock: 8 in 4:2:0, 16 in 4:2:2.
    pub(crate) fn chroma_lines(&self) -> usize {
        match self.chroma {
            ChromaFormat::Yuv420 => 8,
            ChromaFormat::Yuv422 => 16,
        }
    }

    /// Where row `row`'s samples of plane `plane` start in a frame of `width` samples a line,
    /// and how far apart its lines are there.
    pub(crate) fn row_place(&self, plane: usize, row: usize, width: usize) -> (usize, usize) {
        let lines = if plane == 0 { 16 } else { self.chroma_lines() };
        if self.frame() {
            (row * lines * width, width)
        } else {
            let parity = self.coding.structure.parity();
            ((2 * row * lines + parity) * width, 2 * width)
        }
    }

    /// The part of `frame` that row `row` writes, as an [`Out`].
    pub(crate) fn row_out<'a>(&self, frame: &'a mut Planes, row: usize) -> Out<'a> {
        let [y, cb, cr] = &mut frame.data;
        let mut stride = [0; 3];
        let mut cut = |i: usize, data: &'a mut Vec<u8>| -> &'a mut [u8] {
            let width = frame.width.get(i).copied().unwrap_or(0);
            let (start, s) = self.row_place(i, row, width);
            if let Some(st) = stride.get_mut(i) {
                *st = s;
            }
            data.get_mut(start..).unwrap_or_default()
        };
        let planes = [cut(0, y), cut(1, cb), cut(2, cr)];
        Out { planes, stride }
    }

    /// Blocks in a macroblock (Table 6-20).
    pub(crate) fn block_count(&self) -> usize {
        match self.chroma {
            ChromaFormat::Yuv420 => 6,
            ChromaFormat::Yuv422 => 8,
        }
    }
}

/// The frames a picture predicts from: `forward` (the earlier reference frame), `backward` (in
/// a B-picture, the later one), and `own`, a copy of the frame's first field for a P-field
/// picture that is the frame's second field.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Refs<'a> {
    pub(crate) forward: Option<&'a Planes>,
    pub(crate) backward: Option<&'a Planes>,
    pub(crate) own: Option<&'a Planes>,
}

/// Where one macroblock row's samples go: each plane from the row's first line (of its field,
/// in a field picture), with the distance between the row's lines.
#[derive(Debug)]
pub(crate) struct Out<'a> {
    pub(crate) planes: [&'a mut [u8]; 3],
    pub(crate) stride: [usize; 3],
}

/// What decoding one macroblock row found: which macroblocks it decoded, the concealment motion
/// vector of each that had one (with its field select as 0 or 1), and how many slices failed.
#[derive(Debug, Clone, Default)]
pub(crate) struct RowInfo {
    pub(crate) decoded: Vec<bool>,
    pub(crate) conceal: Vec<Option<[i32; 3]>>,
    pub(crate) errors: u32,
}

impl RowInfo {
    /// Ready for a row of `width` macroblocks.
    pub(crate) fn reset(&mut self, width: usize) {
        self.decoded.clear();
        self.decoded.resize(width, false);
        self.conceal.clear();
        self.conceal.resize(width, None);
        self.errors = 0;
    }
}
