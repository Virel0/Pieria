//! Frames read out of the picture the decoder holds rather than out of a copy of all of it, for the
//! scaler on the processor (docs/decisions/processor-scaling.md).

use std::io;
use std::sync::Arc;

use pieria_core::Error;
use pieria_gpu::decode::{Format, Frame};
use pieria_h264enc::Shared;

use super::super::run::Stopped;
use super::stopped;

/// A frame of H.264 or H.265 as its decoder holds it.
pub(crate) enum Held<'a> {
    H264(&'a pieria_h264::Frame<'a>),
    H265(&'a pieria_hevc::Frame<'a>),
}

/// Takes frames with their `data` empty where the decoder holds them, else as [`super::Sink`] does.
pub(crate) type HeldSink<'s> = dyn FnMut(&Frame<'_>, Option<&Held<'_>>) -> io::Result<()> + 's;

impl Held<'_> {
    /// The bits of a sample as NV12 or P010 has it: 9 bits lie in P010's top ones.
    pub(crate) fn depth(&self) -> u8 {
        match self {
            Self::H264(f) => f.bit_depth,
            Self::H265(f) => f.bit_depth,
        }
        .next_multiple_of(2)
    }

    /// The picture itself for the processor's encoder to read, for as long as that needs it; none
    /// where the encoder can't read it as it lies.
    pub(crate) fn retain(&self) -> Option<Arc<dyn Shared>> {
        Some(match self {
            Self::H264(f) => Arc::new(Retained::H264(f.retain()?)),
            Self::H265(f) => Arc::new(Retained::H265(f.retain()?)),
        })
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
        }
    }

    /// Puts all of it in `out`, as NV12 or P010.
    pub(crate) fn pack(&self, out: &mut Vec<u8>) {
        match self {
            Self::H264(f) => f.pack(out),
            Self::H265(f) => f.pack(out),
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
        }
    }

    fn line(&self, plane: usize, y: usize) -> Option<&[u8]> {
        match self {
            Self::H264(f) => f.line(plane, y),
            Self::H265(f) => f.line(plane, y),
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
