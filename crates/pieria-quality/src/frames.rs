//! Raw frames: the four layouts [`Format`] names, how many bytes a frame takes, and unpacking
//! one frame's bytes into three planes of samples.

use pieria_core::{Error, Limits};

/// How a raw frame's samples are laid out. Every format here is 4:2:0: the two chroma planes
/// are half the luma plane's width and height, rounded up for odd sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// 8-bit samples, one byte each: the Y plane, then U, then V.
    Yuv420p,
    /// 10-bit samples in 16-bit little-endian words, from 0 to 1023: Y, then U, then V.
    Yuv420p10le,
    /// 8-bit samples: the Y plane, then one plane of U and V samples in turn.
    Nv12,
    /// 10-bit samples in the top 10 bits of 16-bit little-endian words, the low 6 bits zero:
    /// the Y plane, then one plane of U and V samples in turn.
    P010,
}

impl Format {
    /// The format with this name, as the `pieria ssim` command spells it: `yuv420p`,
    /// `yuv420p10le`, `nv12` or `p010`.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "yuv420p" => Some(Self::Yuv420p),
            "yuv420p10le" => Some(Self::Yuv420p10le),
            "nv12" => Some(Self::Nv12),
            "p010" => Some(Self::P010),
            _ => None,
        }
    }

    /// Bits per sample: 8 or 10.
    pub fn bits(self) -> u32 {
        match self {
            Self::Yuv420p | Self::Nv12 => 8,
            Self::Yuv420p10le | Self::P010 => 10,
        }
    }

    fn bytes_per_sample(self) -> usize {
        match self {
            Self::Yuv420p | Self::Nv12 => 1,
            Self::Yuv420p10le | Self::P010 => 2,
        }
    }
}

/// A frame's size and format, checked against the [`Limits`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    format: Format,
    /// Width and height of the Y, U and V planes.
    planes: [(usize, usize); 3],
    frame_bytes: usize,
}

impl Layout {
    /// The layout of `format` frames `width` by `height` samples, refused if either is 0 or if
    /// a frame, or the memory comparing two of them takes, would go past `limits`.
    pub fn new(format: Format, width: u32, height: u32, limits: &Limits) -> Result<Self, Error> {
        let too_large = Error::TooLarge {
            at: 0,
            limit: pieria_core::Limit::Allocation,
        };
        if width == 0 || height == 0 {
            return Err(Error::Invalid {
                at: 0,
                what: "a frame with no samples",
            });
        }
        let (w, h) = (u64::from(width), u64::from(height));
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let samples = (w * h).checked_add(2 * cw * ch).ok_or(too_large.clone())?;
        let bytes = samples
            .checked_mul(format.bytes_per_sample() as u64)
            .ok_or(too_large.clone())?;
        let frame_bytes = limits.allocation(bytes, 0)?;
        // Unpacked as 16-bit samples, and the Gaussian window's rows of 64-bit sums.
        limits.allocation(samples.checked_mul(2).ok_or(too_large.clone())?, 0)?;
        limits.allocation(
            w.checked_mul(crate::ssim::WORK_PER_COLUMN)
                .ok_or(too_large)?,
            0,
        )?;
        let size = |v: u64| usize::try_from(v).unwrap_or(usize::MAX);
        let (cw, ch) = (size(cw), size(ch));
        Ok(Self {
            format,
            planes: [(size(w), size(h)), (cw, ch), (cw, ch)],
            frame_bytes,
        })
    }

    /// The format.
    pub fn format(&self) -> Format {
        self.format
    }

    /// Bytes in one frame.
    pub fn frame_bytes(&self) -> usize {
        self.frame_bytes
    }

    /// Width and height of the Y, U and V planes.
    pub fn planes(&self) -> [(usize, usize); 3] {
        self.planes
    }
}

/// One frame's samples, unpacked: the Y, U and V planes, each row after row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frame {
    /// The Y, U and V planes.
    pub planes: [Vec<u16>; 3],
}

impl Frame {
    /// Unpacks the bytes of one frame laid out as `layout` says into this frame's planes,
    /// reusing their memory. `bytes` must be exactly one frame; `at` is where it starts in its
    /// input, for errors, and `what` names the input in an error about a sample.
    pub fn unpack(
        &mut self,
        layout: &Layout,
        bytes: &[u8],
        at: u64,
        what: &'static str,
    ) -> Result<(), Error> {
        let [(w, h), (cw, ch), _] = layout.planes;
        if bytes.len() != layout.frame_bytes {
            return Err(Error::Truncated { at });
        }
        let format = layout.format;
        let words = Samples::new(format, bytes, at, what);
        let [y, u, v] = &mut self.planes;
        let luma = w * h;
        let chroma = cw * ch;
        y.clear();
        u.clear();
        v.clear();
        match format {
            Format::Yuv420p | Format::Yuv420p10le => {
                words.take(0, luma, y)?;
                words.take(luma, chroma, u)?;
                words.take(luma + chroma, chroma, v)?;
            }
            Format::Nv12 | Format::P010 => {
                words.take(0, luma, y)?;
                // U and V in turn: V takes every second sample, and U keeps the rest.
                words.take(luma, 2 * chroma, u)?;
                v.extend(u.iter().skip(1).step_by(2));
                let mut keep = false;
                u.retain(|_| {
                    keep = !keep;
                    keep
                });
            }
        }
        Ok(())
    }
}

/// A frame's bytes read as samples of its format.
struct Samples<'a> {
    format: Format,
    bytes: &'a [u8],
    at: u64,
    what: &'static str,
}

impl<'a> Samples<'a> {
    fn new(format: Format, bytes: &'a [u8], at: u64, what: &'static str) -> Self {
        Self {
            format,
            bytes,
            at,
            what,
        }
    }

    /// Appends `count` samples, from the `first`, to `out`; refuses a 10-bit sample out of
    /// its format's range.
    fn take(&self, first: usize, count: usize, out: &mut Vec<u16>) -> Result<(), Error> {
        let size = self.format.bytes_per_sample();
        let start = first * size;
        let Some(bytes) = self.bytes.get(start..start + count * size) else {
            return Err(Error::Truncated { at: self.at });
        };
        out.reserve(count);
        match self.format {
            Format::Yuv420p | Format::Nv12 => out.extend(bytes.iter().map(|&b| u16::from(b))),
            Format::Yuv420p10le | Format::P010 => {
                let shift = if self.format == Format::P010 { 6 } else { 0 };
                let mut bad = None;
                for (i, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
                    let word = u16::from_le_bytes(*pair);
                    let sample = word >> shift;
                    if sample > 1023 || sample << shift != word {
                        bad.get_or_insert(i);
                    }
                    out.push(sample);
                }
                if let Some(i) = bad {
                    let offset = (start + i * 2) as u64;
                    return Err(Error::Invalid {
                        at: self.at + offset,
                        what: self.what,
                    });
                }
            }
        }
        Ok(())
    }
}
