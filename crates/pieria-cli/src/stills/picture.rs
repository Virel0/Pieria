//! A decoded picture as the decoder lends it, read out as 8-bit planes: NV12 or P010 from a
//! GPU, planar 4:2:0 or 4:2:2 from the MPEG-2 decoder. Samples of 10 bits keep their top 8,
//! rounded.

use pieria_gpu::decode::Frame;
use pieria_mpeg2::Picture;
use pieria_scale::Turn;

/// A picture lent by a decoder.
#[derive(Clone, Copy)]
pub(crate) enum View<'a> {
    Gpu(&'a Frame<'a>),
    Mpeg2(&'a Picture<'a>),
}

/// Planes of 8-bit samples, row after row, with their sizes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Planes {
    pub(crate) luma: Vec<u8>,
    pub(crate) size: (usize, usize),
    pub(crate) cb: Vec<u8>,
    pub(crate) cr: Vec<u8>,
    pub(crate) chroma_size: (usize, usize),
}

impl Planes {
    /// The same picture turned by `turn`, if there's one.
    pub(crate) fn turned(self, turn: Option<Turn>) -> Self {
        let Some(turn) = turn else { return self };
        let plane = |from: &[u8], (width, height): (usize, usize)| {
            let mut to = vec![0; from.len()];
            turn.plane::<1>((from, width), [width, height], &mut to);
            to
        };
        Self {
            luma: plane(&self.luma, self.size),
            size: turn.sides(self.size.into()).into(),
            cb: plane(&self.cb, self.chroma_size),
            cr: plane(&self.cr, self.chroma_size),
            chroma_size: turn.sides(self.chroma_size.into()).into(),
        }
    }
}

impl View<'_> {
    /// The picture's width and height.
    pub(crate) fn size(&self) -> (usize, usize) {
        match self {
            Self::Gpu(f) => (f.size[0] as usize, f.size[1] as usize),
            Self::Mpeg2(p) => p.size(0),
        }
    }

    /// The matrix the picture's own headers name (ITU-T H.273's numbers): MPEG-2's sequence
    /// display extension; none from a GPU, whose stream's is the probe's.
    pub(crate) fn matrix(&self) -> Option<u8> {
        match self {
            Self::Gpu(_) => None,
            Self::Mpeg2(p) => p.sequence.colour.map(|c| c.matrix),
        }
    }

    /// Whether a GPU's picture holds two bytes a sample (P010).
    fn wide(frame: &Frame<'_>) -> bool {
        let (w, h) = (frame.size[0] as usize, frame.size[1] as usize);
        let samples = w * h + 2 * w.div_ceil(2) * h.div_ceil(2);
        frame.data.len() >= 2 * samples
    }

    /// The luma plane.
    pub(crate) fn luma(&self) -> Vec<u8> {
        let (w, h) = self.size();
        match self {
            Self::Gpu(f) if Self::wide(f) => narrow(f.data.get(..2 * w * h).unwrap_or_default()),
            Self::Gpu(f) => f.data.get(..w * h).unwrap_or_default().to_vec(),
            Self::Mpeg2(p) => p.lines(0).flatten().copied().collect(),
        }
    }

    /// The luma plane alone, the chroma planes left empty.
    pub(crate) fn luma_planes(&self) -> Planes {
        Planes {
            luma: self.luma(),
            size: self.size(),
            cb: Vec::new(),
            cr: Vec::new(),
            chroma_size: (0, 0),
        }
    }

    /// Every plane.
    pub(crate) fn planes(&self) -> Planes {
        let (w, h) = self.size();
        let luma = self.luma();
        let (cb, cr, chroma_size) = match self {
            Self::Gpu(f) => {
                let size = (w.div_ceil(2), h.div_ceil(2));
                let n = size.0 * size.1;
                let pairs = if Self::wide(f) {
                    narrow(
                        f.data
                            .get(2 * w * h..2 * (w * h + 2 * n))
                            .unwrap_or_default(),
                    )
                } else {
                    f.data
                        .get(w * h..w * h + 2 * n)
                        .unwrap_or_default()
                        .to_vec()
                };
                let cb = pairs.iter().step_by(2).copied().collect();
                let cr = pairs.iter().skip(1).step_by(2).copied().collect();
                (cb, cr, size)
            }
            Self::Mpeg2(p) => (
                p.lines(1).flatten().copied().collect(),
                p.lines(2).flatten().copied().collect(),
                p.size(1),
            ),
        };
        Planes {
            luma,
            size: (w, h),
            cb,
            cr,
            chroma_size,
        }
    }
}

/// Little-endian 16-bit samples, their top 8 bits rounded.
fn narrow(wide: &[u8]) -> Vec<u8> {
    wide.as_chunks::<2>()
        .0
        .iter()
        .map(|&s| ((u32::from(u16::from_le_bytes(s)) + 0x80) >> 8).min(255) as u8)
        .collect()
}

#[cfg(test)]
mod tests;
