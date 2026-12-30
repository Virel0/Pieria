//! The headers above the slices (H.262 6.2.2 to 6.2.3 and their semantics in 6.3): the sequence
//! header and its extensions, the group of pictures header, the picture header and the
//! extensions after it. Each reader takes a header's bytes after its start code.

use pieria_core::Error;

use crate::bits::Bits;
use crate::tables::{DEFAULT_INTRA, SCAN};

/// A sequence's chroma format (Table 6-5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromaFormat {
    /// 4:2:0: chroma at half the width and half the height.
    Yuv420,
    /// 4:2:2: chroma at half the width and the full height.
    Yuv422,
}

/// A sequence display extension's colour description (6.3.6), as Tables 6-7 to 6-9 number
/// them, the same code points ITU-T H.273 uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colour {
    /// `colour_primaries`.
    pub primaries: u8,
    /// `transfer_characteristics`.
    pub transfer: u8,
    /// `matrix_coefficients`.
    pub matrix: u8,
}

/// What a sequence header and its extensions say about the pictures (6.3.3 to 6.3.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sequence {
    /// `horizontal_size`: the width of the pictures' displayable part, in luma samples.
    pub width: u32,
    /// `vertical_size`: the height of the frames' displayable part, in lines.
    pub height: u32,
    /// Whether this is MPEG-1 video: a sequence header without MPEG-2's extension after it.
    pub mpeg1: bool,
    /// `aspect_ratio_information` (Table 6-3): 1 square samples, 2 a 3:4 display, 3 9:16,
    /// 4 1:2.21. In MPEG-1 video a sample's shape (D.9.8).
    pub aspect_ratio: u8,
    /// `frame_rate_code` (Table 6-4).
    pub frame_rate_code: u8,
    /// `frame_rate_extension_n` and `frame_rate_extension_d`.
    pub frame_rate_extension: (u8, u8),
    /// `profile_and_level_indication`.
    pub profile_and_level: u8,
    /// `progressive_sequence`: every picture is a progressive frame.
    pub progressive: bool,
    /// The chroma format.
    pub chroma: ChromaFormat,
    /// `low_delay`: no B-pictures.
    pub low_delay: bool,
    /// The sequence display extension's `video_format`, if there is one.
    pub video_format: Option<u8>,
    /// The colour description, if the display extension has one.
    pub colour: Option<Colour>,
    /// The display extension's `display_horizontal_size` and `display_vertical_size`.
    pub display_size: Option<(u32, u32)>,
}

/// Table 6-4's frame rates for codes 1 to 8.
const FRAME_RATES: [(u32, u32); 8] = [
    (24_000, 1001),
    (24, 1),
    (25, 1),
    (30_000, 1001),
    (30, 1),
    (50, 1),
    (60_000, 1001),
    (60, 1),
];

/// MPEG-1's sample shapes for aspect codes 1 to 14, as ffprobe gives them
/// (`docs/observations/mpeg1.md`).
const MPEG1_ASPECTS: [(u32, u32); 14] = [
    (1, 1),
    (49, 33),
    (64, 45),
    (239, 182),
    (36, 29),
    (32, 27),
    (169, 151),
    (178, 163),
    (54, 53),
    (196, 201),
    (187, 200),
    (200, 219),
    (127, 147),
    (134, 161),
];

impl Sequence {
    /// The frame rate as a fraction, from the code and its extension; `None` for a reserved
    /// code.
    pub fn frame_rate(&self) -> Option<(u32, u32)> {
        let index = usize::from(self.frame_rate_code).checked_sub(1)?;
        let (num, den) = FRAME_RATES.get(index).copied()?;
        let (n, d) = self.frame_rate_extension;
        Some((num * (u32::from(n) + 1), den * (u32::from(d) + 1)))
    }

    /// The shape of a sample as a reduced fraction, from the aspect code and the size the
    /// display extension gives, or the picture's size without one (6.3.3); `None` for a
    /// reserved code.
    pub fn sample_aspect_ratio(&self) -> Option<(u32, u32)> {
        if self.mpeg1 {
            let index = usize::from(self.aspect_ratio).checked_sub(1)?;
            return MPEG1_ASPECTS.get(index).copied();
        }
        let (w, h) = self.display_size.unwrap_or((self.width, self.height));
        let (w, h) = (u64::from(w), u64::from(h));
        // SAR = DAR * height / width, where the table gives height ÷ width of the display.
        let (num, den) = match self.aspect_ratio {
            1 => return Some((1, 1)),
            2 => (4 * h, 3 * w),
            3 => (16 * h, 9 * w),
            4 => (221 * h, 100 * w),
            _ => return None,
        };
        let g = gcd(num, den).max(1);
        Some((u32::try_from(num / g).ok()?, u32::try_from(den / g).ok()?))
    }

    /// The width of the coded pictures: whole macroblocks.
    pub fn coded_width(&self) -> u32 {
        self.width.div_ceil(16) * 16
    }

    /// The height of the coded frames: whole macroblocks, or whole pairs of field macroblocks
    /// when the sequence may hold interlaced frames (6.3.3).
    pub fn coded_height(&self) -> u32 {
        if self.progressive {
            self.height.div_ceil(16) * 16
        } else {
            self.height.div_ceil(32) * 32
        }
    }

    /// The macroblock rows of a picture of `structure`: a frame's, or a field's half as many.
    pub(crate) fn mb_rows(&self, structure: Structure) -> usize {
        let lines = if structure == Structure::Frame {
            16
        } else {
            32
        };
        self.coded_height() as usize / lines
    }
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// The four weighting matrices `W[w]` of 7.4.2.1, each row by row: intra and non-intra
/// luminance, intra and non-intra chrominance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Matrices(pub(crate) [[u8; 64]; 4]);

impl Default for Matrices {
    fn default() -> Self {
        Self([DEFAULT_INTRA, [16; 64], DEFAULT_INTRA, [16; 64]])
    }
}

impl Matrices {
    /// The matrices in the order a stream sends their weights, the default zigzag (7.3.1).
    pub(crate) fn as_sent(&self) -> [[u8; 64]; 4] {
        self.0
            .map(|m| SCAN[0].map(|place| m.get(usize::from(place)).copied().unwrap_or(0)))
    }

    /// The same with 1 in place of a weight of 0, which H.262 doesn't allow (6.3.11).
    pub(crate) fn without_zeros(&self) -> Self {
        Self(self.0.map(|m| m.map(|weight| weight.max(1))))
    }

    /// Reads a matrix sent in the default zigzag order (7.3.1) into the matrices `which`
    /// lists.
    fn load(&mut self, bits: &mut Bits<'_>, which: &[usize]) {
        let mut m = [0u8; 64];
        for &place in &SCAN[0] {
            if let Some(w) = m.get_mut(usize::from(place)) {
                *w = bits.read(8) as u8;
            }
        }
        for &i in which {
            if let Some(slot) = self.0.get_mut(i) {
                *slot = m;
            }
        }
    }
}

/// An error for a header that breaks a rule, at byte `at` of the stream.
pub(crate) fn invalid(at: u64, what: &'static str) -> Error {
    Error::Invalid { at, what }
}

/// Fails with [`Error::Truncated`] if `bits` read past the header's end.
fn whole(bits: &Bits<'_>, at: u64) -> Result<(), Error> {
    if bits.overrun() {
        return Err(Error::Truncated { at });
    }
    Ok(())
}

/// A sequence header (6.2.2.1): the sequence's size, aspect, frame rate and any matrices it
/// loads, which replace the defaults (6.3.11). The sequence extension, read next, completes it.
pub(crate) fn sequence_header(body: &[u8], at: u64) -> Result<(Sequence, Matrices), Error> {
    let mut b = Bits::new(body);
    let width = b.read(12);
    let height = b.read(12);
    let aspect_ratio = b.read(4) as u8;
    let frame_rate_code = b.read(4) as u8;
    b.skip(18 + 1 + 10 + 1); // bit rate, marker, VBV buffer size, constrained parameters
    let mut matrices = Matrices::default();
    if b.bit() {
        matrices.load(&mut b, &[0, 2]);
    }
    if b.bit() {
        matrices.load(&mut b, &[1, 3]);
    }
    whole(&b, at)?;
    if width == 0 || height == 0 {
        return Err(invalid(at, "an MPEG-2 sequence header with no size"));
    }
    let sequence = Sequence {
        width,
        height,
        mpeg1: false,
        aspect_ratio,
        frame_rate_code,
        frame_rate_extension: (0, 0),
        profile_and_level: 0,
        progressive: true,
        chroma: ChromaFormat::Yuv420,
        low_delay: false,
        video_format: None,
        colour: None,
        display_size: None,
    };
    Ok((sequence, matrices))
}

/// A sequence extension (6.2.2.3) after its identifier, completing `s`.
pub(crate) fn sequence_extension(b: &mut Bits<'_>, s: &mut Sequence, at: u64) -> Result<(), Error> {
    s.profile_and_level = b.read(8) as u8;
    s.progressive = b.bit();
    s.chroma = match b.read(2) {
        1 => ChromaFormat::Yuv420,
        2 => ChromaFormat::Yuv422,
        3 => {
            return Err(Error::Unsupported {
                at,
                what: "MPEG-2 video in 4:4:4",
            });
        }
        _ => return Err(invalid(at, "a reserved MPEG-2 chroma format")),
    };
    s.width |= b.read(2) << 12;
    s.height |= b.read(2) << 12;
    b.skip(12 + 1 + 8); // bit rate extension, marker, VBV buffer size extension
    s.low_delay = b.bit();
    s.frame_rate_extension = (b.read(2) as u8, b.read(5) as u8);
    whole(b, at)
}

/// A sequence display extension (6.2.2.4) after its identifier.
pub(crate) fn display_extension(b: &mut Bits<'_>, s: &mut Sequence, at: u64) -> Result<(), Error> {
    s.video_format = Some(b.read(3) as u8);
    s.colour = b.bit().then(|| Colour {
        primaries: b.read(8) as u8,
        transfer: b.read(8) as u8,
        matrix: b.read(8) as u8,
    });
    let w = b.read(14);
    b.skip(1);
    let h = b.read(14);
    // A size of 0 says nothing: the picture's own size stands (6.3.3).
    s.display_size = (w > 0 && h > 0).then_some((w, h));
    whole(b, at)
}

/// A group of pictures header (6.2.2.6): its `closed_gop` and `broken_link` flags.
pub(crate) fn group_header(body: &[u8], at: u64) -> Result<(bool, bool), Error> {
    let mut b = Bits::new(body);
    b.skip(25); // time code
    let flags = (b.bit(), b.bit());
    whole(&b, at)?;
    Ok(flags)
}

/// A picture's coding type (Table 6-12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureType {
    /// Intra-coded.
    I,
    /// Predictive-coded.
    P,
    /// Bidirectionally predictive-coded.
    B,
}

/// A picture header (6.2.3): its temporal reference and coding type.
pub(crate) fn picture_header(body: &[u8], at: u64) -> Result<(u16, PictureType), Error> {
    let mut b = Bits::new(body);
    let temporal_reference = b.read(10) as u16;
    let kind = match b.read(3) {
        1 => PictureType::I,
        2 => PictureType::P,
        3 => PictureType::B,
        4 => {
            return Err(Error::Unsupported {
                at,
                what: "MPEG-1's DC-only pictures",
            });
        }
        _ => return Err(invalid(at, "a reserved MPEG-2 picture coding type")),
    };
    whole(&b, at)?;
    Ok((temporal_reference, kind))
}

/// What an MPEG-1 picture header says after the coding type, as the coding extension that would
/// say the same of an MPEG-2 picture (D.9.14), and whether its forward and backward vectors are
/// in whole samples (`full_pel_forward_vector` and its twin, D.9.7).
pub(crate) fn mpeg1_coding(
    body: &[u8],
    kind: PictureType,
    at: u64,
) -> Result<(Coding, [bool; 2]), Error> {
    let mut b = Bits::new(body);
    b.skip(10 + 3 + 16); // temporal reference, coding type, VBV delay
    let mut coding = Coding {
        frame_pred_frame_dct: true,
        progressive_frame: true,
        ..Coding::concealing(Structure::Frame)
    };
    let mut full_pel = [false; 2];
    let directions = match kind {
        PictureType::I => 0,
        PictureType::P => 1,
        PictureType::B => 2,
    };
    for (full, f_code) in full_pel.iter_mut().zip(&mut coding.f_code).take(directions) {
        *full = b.bit();
        *f_code = [b.read(3) as u8; 2];
    }
    whole(&b, at)?;
    Ok((coding, full_pel))
}

/// Which part of a frame a picture codes (Table 6-14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Structure {
    /// The top field.
    Top,
    /// The bottom field.
    Bottom,
    /// Both fields: a frame picture.
    Frame,
}

impl Structure {
    /// The field's parity, 0 top and 1 bottom; 0 for a frame.
    pub(crate) fn parity(self) -> usize {
        usize::from(self == Self::Bottom)
    }
}

/// A picture coding extension (6.2.3.1), each field as the specification names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coding {
    /// `f_code[s][t]`: forward then backward, each horizontal then vertical.
    pub f_code: [[u8; 2]; 2],
    /// `intra_dc_precision`, 0 for 8 bits to 3 for 11.
    pub intra_dc_precision: u8,
    /// `picture_structure`.
    pub structure: Structure,
    /// `top_field_first`.
    pub top_field_first: bool,
    /// `frame_pred_frame_dct`.
    pub frame_pred_frame_dct: bool,
    /// `concealment_motion_vectors`.
    pub concealment_motion_vectors: bool,
    /// `q_scale_type`.
    pub q_scale_type: bool,
    /// `intra_vlc_format`.
    pub intra_vlc_format: bool,
    /// `alternate_scan`.
    pub alternate_scan: bool,
    /// `repeat_first_field`.
    pub repeat_first_field: bool,
    /// `progressive_frame`.
    pub progressive_frame: bool,
}

impl Coding {
    /// The coding of a field picture that never came, for concealing it.
    pub(crate) fn concealing(structure: Structure) -> Self {
        Self {
            f_code: [[15; 2]; 2],
            intra_dc_precision: 0,
            structure,
            top_field_first: false,
            frame_pred_frame_dct: false,
            concealment_motion_vectors: false,
            q_scale_type: false,
            intra_vlc_format: false,
            alternate_scan: false,
            repeat_first_field: false,
            progressive_frame: false,
        }
    }
}

/// A picture coding extension after its identifier.
pub(crate) fn coding_extension(b: &mut Bits<'_>, at: u64) -> Result<Coding, Error> {
    let f_code = [
        [b.read(4) as u8, b.read(4) as u8],
        [b.read(4) as u8, b.read(4) as u8],
    ];
    let intra_dc_precision = b.read(2) as u8;
    let structure = match b.read(2) {
        1 => Structure::Top,
        2 => Structure::Bottom,
        3 => Structure::Frame,
        _ => return Err(invalid(at, "a reserved MPEG-2 picture structure")),
    };
    let c = Coding {
        f_code,
        intra_dc_precision,
        structure,
        top_field_first: b.bit(),
        frame_pred_frame_dct: b.bit(),
        concealment_motion_vectors: b.bit(),
        q_scale_type: b.bit(),
        intra_vlc_format: b.bit(),
        alternate_scan: b.bit(),
        repeat_first_field: b.bit(),
        progressive_frame: {
            b.skip(1); // chroma_420_type
            b.bit()
        },
    };
    whole(b, at)?;
    Ok(c)
}

/// A quant matrix extension (6.2.3.2) after its identifier, loading matrices into `m`.
pub(crate) fn quant_matrix_extension(
    b: &mut Bits<'_>,
    m: &mut Matrices,
    at: u64,
) -> Result<(), Error> {
    for which in [&[0, 2][..], &[1, 3], &[2], &[3]] {
        if b.bit() {
            m.load(b, which);
        }
    }
    whole(b, at)
}

#[cfg(test)]
mod tests;
