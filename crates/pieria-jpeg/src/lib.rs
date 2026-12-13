//! A baseline JPEG encoder written from ITU-T T.81 (1992) and the JFIF 1.02 format, for the
//! pictures Pieria makes: seek-bar previews and other stills from video.
//!
//! [`encode`] takes a picture already in full-range Y'CbCr, as JFIF has it: a luma plane, and
//! either no chroma (greyscale, one component) or Cb and Cr planes half as wide and half as high
//! as the luma, rounded up (4:2:0: the luma sampled 2×2 and each chroma 1×1 in the frame
//! header, T.81 A.1.1). Samples are 8 bits; blocks past the picture's right and bottom edges
//! repeat its last column and row.
//!
//! The quantization tables are T.81's examples (annex K, tables K.1 for luma and K.2 for
//! chroma), each value scaled by [`Settings::scale`] percent, rounded and kept within 1 to 255.
//! The Huffman tables are made for each picture from how often it uses each symbol (annex
//! K.2), so every table holds only the codes its picture needs. The output is one sequential
//! DCT-based frame with one interleaved scan, Huffman-coded (SOF0), without restart markers,
//! after a JFIF APP0 segment (version 1.02, square pixels, no thumbnail).

#![forbid(unsafe_code)]

mod dct;
mod huffman;
mod tables;
mod writing;

#[cfg(any(test, feature = "check"))]
pub mod check;

use pieria_core::Error;

pub use writing::encode;

/// A picture to encode: its size and planes, each row after row with no padding.
#[derive(Debug, Clone, Copy)]
pub struct Picture<'a> {
    /// Its width in pixels, 1 to 65535.
    pub width: u16,
    /// Its height in pixels, 1 to 65535.
    pub height: u16,
    /// The luma samples: `width × height`.
    pub luma: &'a [u8],
    /// The Cb and Cr samples, each `⌈width / 2⌉ × ⌈height / 2⌉`; none for greyscale.
    pub chroma: Option<[&'a [u8]; 2]>,
}

impl Picture<'_> {
    /// The width and height of the chroma planes of a picture this size: half, rounded up.
    pub fn chroma_size(width: u16, height: u16) -> (usize, usize) {
        (
            usize::from(width).div_ceil(2),
            usize::from(height).div_ceil(2),
        )
    }

    /// Whether the planes are as large as the size says; refused otherwise.
    fn check(&self) -> Result<(), Error> {
        let (w, h) = (usize::from(self.width), usize::from(self.height));
        if w == 0 || h == 0 {
            return Err(invalid("a picture with no pixels"));
        }
        if self.luma.len() != w * h {
            return Err(invalid("a luma plane of another size than the picture's"));
        }
        let (cw, ch) = Self::chroma_size(self.width, self.height);
        if let Some(planes) = self.chroma
            && planes.iter().any(|p| p.len() != cw * ch)
        {
            return Err(invalid(
                "a chroma plane of another size than half the picture's",
            ));
        }
        Ok(())
    }
}

/// How a picture is encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// The quantization tables, as a percentage of T.81's example tables: 100 uses them as
    /// they are, smaller values keep more detail in more bytes, larger ones fewer. From 1.
    pub scale: u16,
}

impl Default for Settings {
    /// The example tables as they are.
    fn default() -> Self {
        Self { scale: 100 }
    }
}

/// An error for a picture or setting the encoder refuses.
fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}
