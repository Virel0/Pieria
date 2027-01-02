//! Frames read out of the picture the decoder holds rather than out of a copy of all of it, for the
//! scaler on the processor (docs/decisions/processor-scaling.md).

use std::io;
use std::sync::Arc;

use pieria_core::Error;
use pieria_deinterlace::{Fields, Lying};
use pieria_gpu::decode::{Format, Frame};
use pieria_h264enc::Shared;

use super::super::run::Stopped;
use super::stopped;

/// A frame of H.264 or H.265 as its decoder holds it, or as it was kept of it, with its size.
pub(crate) enum Held<'a> {
    H264(&'a pieria_h264::Frame<'a>),
    H265(&'a pieria_hevc::Frame<'a>),
    Kept(&'a Kept, [u32; 2]),
}

/// Takes frames with their `data` empty where the decoder holds them, else as [`super::Sink`] does.
pub(crate) type HeldSink<'s> = dyn FnMut(&Frame<'_>, Option<&Held<'_>>) -> io::Result<()> + 's;

impl Held<'_> {
    /// The bits of a sample as NV12 or P010 has it: 9 bits lie in P010's top ones.
    pub(crate) fn depth(&self) -> u8 {
        match self {
            Self::H264(f) => f.bit_depth,
            Self::H265(f) => f.bit_depth,
            Self::Kept(..) => 8,
        }
        .next_multiple_of(2)
    }

    /// The picture itself for the processor's encoder to read, for as long as that needs it; none
    /// where the encoder can't read it as it lies.
    pub(crate) fn retain(&self) -> Option<Arc<dyn Shared>> {
        Some(match self {
            Self::H264(f) => Arc::new(Retained::H264(f.retain()?)),
            Self::H265(f) => Arc::new(Retained::H265(f.retain()?)),
            Self::Kept(kept, _) => match kept {
                Kept::Fields(f) => Arc::new(Retained::H264(f.whole()?)),
                Kept::Shared(picture) => Arc::clone(picture),
                Kept::Copied(_) => return None,
            },
        })
    }

    /// The picture, to be read for longer than the frame is there; none above 8 bits.
    pub(crate) fn keep(&self) -> Option<Kept> {
        if self.depth() != 8 {
            return None;
        }
        // What the decoder can't share, as decoding it stopped part way, is copied.
        let copied = |f: &pieria_h264::Frame<'_>| {
            let mut samples = Vec::new();
            f.write_planar(&mut samples).ok()?;
            Some(Kept::Copied(samples))
        };
        match self {
            Self::H264(f) => f.retain_fields().map(Kept::Fields).or_else(|| copied(f)),
            _ => self.retain().map(Kept::Shared),
        }
    }

    /// Writes all of it to `out`, as NV12 or P010: H.264's from the picture, with no copy of
    /// all of it made first; H.265's through `room`.
    pub(crate) fn write(&self, out: &mut dyn io::Write, room: &mut Vec<u8>) -> io::Result<()> {
        match self {
            Self::H264(f) => f.write_packed(out),
            Self::H265(f) => {
                f.pack(room);
                out.write_all(room)
            }
            Self::Kept(..) => {
                self.pack(room);
                out.write_all(room)
            }
        }
    }

    /// Puts all of it in `out`, as NV12 or P010.
    pub(crate) fn pack(&self, out: &mut Vec<u8>) {
        match self {
            Self::H264(f) => f.pack(out),
            Self::H265(f) => f.pack(out),
            Self::Kept(kept, size) => {
                let [w, h] = size.map(|side| side as usize);
                let (wide, high) = (w.div_ceil(2), h.div_ceil(2));
                out.resize(w * h + 2 * wide * high, 0);
                let picture = kept.lying(*size);
                let (luma, chroma) = out.split_at_mut(w * h);
                for (y, row) in luma.chunks_exact_mut(w.max(1)).enumerate() {
                    lying_row(&picture, false, y, row);
                }
                for (y, row) in chroma.chunks_exact_mut((2 * wide).max(1)).enumerate() {
                    lying_row(&picture, true, y, row);
                }
            }
        }
    }
}

/// A picture of 8 bits its decoder had, kept to make others whole by.
pub(crate) enum Kept {
    /// H.264's, whose fields may have been decoded apart.
    Fields(pieria_h264::RetainedFields),
    /// One whose lines lie in one buffer.
    Shared(Arc<dyn Shared>),
    /// A copy, with all of Cb and then all of Cr.
    Copied(Vec<u8>),
}

impl Kept {
    /// Where the samples of the picture, of `size`, lie.
    pub(crate) fn lying(&self, size: [u32; 2]) -> Lying<'_> {
        let planes = [0, 1, 2].map(|plane| match self {
            Self::Fields(picture) => {
                let (samples, stride) = picture.plane(plane);
                Fields { samples, stride }
            }
            Self::Shared(picture) => together(picture.plane(plane)),
            Self::Copied(samples) => {
                let [w, h] = size.map(|side| side as usize);
                let (wide, high) = (w.div_ceil(2), h.div_ceil(2));
                let (start, wide) = match plane {
                    0 => (0, w),
                    _ => (w * h + (plane - 1) * wide * high, wide),
                };
                together((samples.get(start..).unwrap_or_default(), wide))
            }
        });
        Lying { size, planes }
    }
}

/// The fields of a plane whose lines lie `stride` samples apart.
fn together((samples, stride): (&[u8], usize)) -> Fields<'_> {
    Fields {
        samples: [samples, samples.get(stride..).unwrap_or_default()],
        stride: 2 * stride,
    }
}

/// Writes row `y` of luma, or of Cb and Cr in turns (`chroma`), of `picture` to `out`.
fn lying_row(picture: &Lying<'_>, chroma: bool, y: usize, out: &mut [u8]) {
    if !chroma {
        if let Some(line) = picture.line(0, y) {
            out.iter_mut().zip(line).for_each(|(to, &from)| *to = from);
        }
        return;
    }
    if let (Some(cb), Some(cr)) = (picture.line(1, y), picture.line(2, y)) {
        let pairs = out.as_chunks_mut::<2>().0.iter_mut();
        for ((pair, &cb), &cr) in pairs.zip(cb).zip(cr) {
            *pair = [cb, cr];
        }
    }
}

/// A picture its decoder and the processor's encoder both hold.
#[derive(Debug)]
enum Retained {
    H264(pieria_h264::Retained),
    H265(pieria_hevc::Retained),
}

impl Shared for Retained {
    fn plane(&self, plane: usize) -> (&[u8], usize) {
        match self {
            Self::H264(p) => p.plane(plane),
            Self::H265(p) => p.plane(plane),
        }
    }
}

impl pieria_scale::Rows for Held<'_> {
    fn row(&self, chroma: bool, y: usize, out: &mut [u8]) {
        match self {
            Self::H264(f) => f.row(chroma, y, out),
            Self::H265(f) => f.row(chroma, y, out),
            Self::Kept(kept, size) => lying_row(&kept.lying(*size), chroma, y, out),
        }
    }

    fn line(&self, plane: usize, y: usize) -> Option<&[u8]> {
        match self {
            Self::H264(f) => f.line(plane, y),
            Self::H265(f) => f.line(plane, y),
            Self::Kept(kept, size) => kept.lying(*size).line(plane, y),
        }
    }
}

/// Hands an H.265 frame to `sink`, `held` where the decoder has it or whole.
pub(super) fn of_hevc(
    f: &pieria_hevc::Frame<'_>,
    (sink, held): (&mut HeldSink<'_>, bool),
) -> io::Result<()> {
    let at = Held::H265(f);
    sink(&frame(f.size, f.data, f.order, f.tag), held.then_some(&at))
}

/// Has the H.264 decoder take `step`, the frames it hands on going to `sink`, `held` where the
/// decoder has them or whole. A frame of another bit depth than the first picture's `format` is
/// refused, as AV1's is: the summary and the frames' layout are the first one's.
pub(super) fn of_one_depth(
    format: Option<Format>,
    (sink, held): (&mut HeldSink<'_>, bool),
    step: impl FnOnce(&mut pieria_h264::Sink<'_>) -> Result<(), pieria_h264::DecodeError>,
) -> Result<(), Stopped> {
    let mut changed = false;
    let ran = step(&mut |f| {
        if format.is_some_and(|first| first.bit_depth != f.bit_depth) {
            changed = true;
            return Err(io::ErrorKind::Unsupported.into());
        }
        let at = Held::H264(f);
        sink(&frame(f.size, f.data, f.order, f.tag), held.then_some(&at))
    });
    if changed {
        return Err(stopped(Error::Unsupported {
            at: 0,
            what: "an H.264 stream whose bit depth changes",
        }));
    }
    ran.map_err(Stopped::from)
}

/// A frame of the processor's decoders as the GPU decoders hand theirs on: the same layout.
pub(super) fn frame(size: [u32; 2], data: &[u8], order: i32, tag: Option<u64>) -> Frame<'_> {
    Frame {
        size,
        data,
        order,
        tag,
    }
}
