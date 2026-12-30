//! VC-1's stream headers, from SMPTE ST 421:2013, free from SMPTE: the Advanced profile's
//! sequence header (clause 6.1) and entry-point header (6.2), found by their start codes in the
//! byte stream (annex E), and the Simple and Main profiles' sequence metadata, which a container
//! carries instead (annex J), alone or in the serialized layout of annex L ([`metadata`]); and
//! the picture layer a decoder that doesn't read it takes as values ([`parse_picture`]).
//!
//! VC-1's start codes and emulation prevention (annex E) are H.264's: a `00 00 01` prefix then a
//! suffix byte naming the unit, and a `03` after two zero bytes inside it. So [`crate::nal`]
//! splits and unescapes the units, each starting with its suffix.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::{invalid, nal};

mod bitplane;
mod metadata;
mod picture;

pub use bitplane::Plane;
pub use metadata::{SequenceLayer, SimpleMain, StructC, parse_sequence_layer, parse_struct_c};
pub use picture::{
    Coding, Dquant, FieldFrame, FieldHeader, FrameCoding, MvMode, PictureHeader, PictureType,
    Planes, SliceHeader, is_shown_early, parse_field, parse_field_frame, parse_field_slice,
    parse_picture, parse_slice,
};

/// The start code suffix of a sequence header (annex E, table 256).
pub const SEQUENCE_HEADER: u8 = 0x0F;
/// The start code suffix of an entry-point header.
pub const ENTRY_POINT: u8 = 0x0E;
/// The start code suffix of a frame.
pub const FRAME: u8 = 0x0D;
/// The start code suffix of an interlaced frame's second field.
pub const FIELD: u8 = 0x0C;
/// The start code suffix of a slice.
pub const SLICE: u8 = 0x0B;
/// The start code suffix of the end of a sequence.
pub const END_OF_SEQUENCE: u8 = 0x0A;

/// A VC-1 profile (clause 6.1.1 and annex J.1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Profile {
    /// The Simple profile.
    #[default]
    Simple,
    /// The Main profile.
    Main,
    /// The Advanced profile.
    Advanced,
}

impl Profile {
    /// The profile's number as the sequence header's 2-bit `PROFILE` would code it: 0 Simple,
    /// 1 Main, 3 Advanced. Annex J's 4-bit codes (0, 4, 12) are these shifted up two bits.
    pub fn number(self) -> u8 {
        match self {
            Self::Simple => 0,
            Self::Main => 1,
            Self::Advanced => 3,
        }
    }

    /// The profile's name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Simple => "Simple",
            Self::Main => "Main",
            Self::Advanced => "Advanced",
        }
    }
}

/// An Advanced profile sequence header (clause 6.1, table 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sequence {
    /// `LEVEL`: 0 to 4 are levels L0 to L4; 5 to 7 are reserved, kept as written.
    pub level: u8,
    /// `FRMRTQ_POSTPROC` and `BITRTQ_POSTPROC`, the post-processing indicators of table 6.
    pub postproc: (u8, u8),
    /// `POSTPROCFLAG`: whether pictures carry post-processing hints.
    pub postproc_flag: bool,
    /// The largest coded width in the sequence, `MAX_CODED_WIDTH` × 2 + 2.
    pub max_coded_width: u32,
    /// The largest coded height, `MAX_CODED_HEIGHT` × 2 + 2.
    pub max_coded_height: u32,
    /// `PULLDOWN`: whether pictures carry repeat-frame or field-order flags.
    pub pulldown: bool,
    /// `INTERLACE`: whether pictures may be coded interlaced.
    pub interlace: bool,
    /// `TFCNTRFLAG`: whether pictures carry a frame counter.
    pub frame_counter: bool,
    /// `FINTERPFLAG`: whether pictures carry a frame interpolation hint.
    pub frame_interpolation: bool,
    /// `PSF`: whether the source was progressive segmented frames, to be shown as progressive.
    pub psf: bool,
    /// The display size, `DISP_HORIZ_SIZE` + 1 by `DISP_VERT_SIZE` + 1, if the display
    /// extension gives one.
    pub display_size: Option<(u32, u32)>,
    /// `ASPECT_RATIO` as written, if the display extension has it.
    pub aspect_ratio: Option<u8>,
    /// The shape of a sample, width to height: table 7's, or `ASPECT_HORIZ_SIZE` + 1 to
    /// `ASPECT_VERT_SIZE` + 1 for code 15. None for code 0 (unspecified) and 14 (reserved).
    pub sample_aspect_ratio: Option<(u32, u32)>,
    /// Frames per second as a fraction, if coded: tables 8 and 9's numerator and denominator,
    /// or `FRAMERATEEXP` + 1 over 32. None for the forbidden and reserved codes.
    pub frame_rate: Option<(u32, u32)>,
    /// `COLOR_PRIM`, `TRANSFER_CHAR` and `MATRIX_COEF` as written (tables 10 to 12), if coded.
    pub colour: Option<(u8, u8, u8)>,
    /// `HRD_NUM_LEAKY_BUCKETS`, if the sequence has HRD parameters: each entry-point header
    /// then has that many fullness bytes.
    pub hrd_buckets: Option<u8>,
}

/// An entry-point header (clause 6.2, table 14): a point decoding can start from, with the
/// coding tools in use until the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryPoint {
    /// `BROKEN_LINK`: the B-pictures after it lack the earlier anchor they refer to.
    pub broken_link: bool,
    /// `CLOSED_ENTRY`: no B-picture after it refers to a picture before it.
    pub closed_entry: bool,
    /// `PANSCAN_FLAG`.
    pub panscan: bool,
    /// `REFDIST_FLAG`.
    pub refdist: bool,
    /// `LOOPFILTER`.
    pub loop_filter: bool,
    /// `FASTUVMC`.
    pub fast_uv_mc: bool,
    /// `EXTENDED_MV`.
    pub extended_mv: bool,
    /// `DQUANT`, 0 to 2; 3 is reserved, kept as written.
    pub dquant: u8,
    /// `VSTRANSFORM`.
    pub vstransform: bool,
    /// `OVERLAP`.
    pub overlap: bool,
    /// `QUANTIZER` (annex J, table 259).
    pub quantizer: u8,
    /// The coded size of the pictures after it, `CODED_WIDTH` × 2 + 2 by `CODED_HEIGHT` × 2 + 2,
    /// if given; otherwise the sequence header's largest.
    pub coded_size: Option<(u32, u32)>,
    /// `EXTENDED_DMV`, false where `EXTENDED_MV` leaves it out.
    pub extended_dmv: bool,
    /// `RANGE_MAPY`, if given.
    pub range_map_y: Option<u8>,
    /// `RANGE_MAPUV`, if given.
    pub range_map_uv: Option<u8>,
}

/// A sequence header with the entry-point header after it, as a stream's start or a
/// container's setup data carries them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stream {
    /// The sequence header.
    pub sequence: Sequence,
    /// The entry-point header in effect for the first frame after it: the last one before
    /// that frame (or before the next sequence header, or the data's end).
    pub entry_point: Option<EntryPoint>,
}

/// The sample aspect ratios of table 7's codes 1 to 13.
const ASPECT_RATIOS: [(u32, u32); 13] = [
    (1, 1),
    (12, 11),
    (10, 11),
    (16, 11),
    (40, 33),
    (24, 11),
    (20, 11),
    (32, 11),
    (80, 33),
    (18, 11),
    (15, 11),
    (64, 33),
    (160, 99),
];

/// Table 8's frame rate numerators, codes 1 to 7.
const RATE_NUMERATORS: [u32; 7] = [24_000, 25_000, 30_000, 50_000, 60_000, 48_000, 72_000];
/// Table 9's frame rate denominators, codes 1 and 2.
const RATE_DENOMINATORS: [u32; 2] = [1000, 1001];

/// The next `n` bits, `n` at most 32.
fn bits(r: &mut BitReader<'_>, n: u32) -> Result<u32, Error> {
    u32::try_from(r.read_bits(n)?).map_err(|_| invalid("more than 32 bits asked for"))
}

/// The next `n` bits as a byte, `n` at most 8.
fn small(r: &mut BitReader<'_>, n: u32) -> Result<u8, Error> {
    u8::try_from(r.read_bits(n)?).map_err(|_| invalid("more than 8 bits asked for"))
}

/// Reads a sequence header from `rbdu`: the bytes after its start code, with emulation
/// prevention taken out. Refused if its profile isn't Advanced (the only one a sequence header
/// may code), its reserved bit isn't 1, or its sampling isn't 4:2:0, the only one allowed.
pub fn parse_sequence_header(rbdu: &[u8]) -> Result<Sequence, Error> {
    let mut r = BitReader::new(rbdu);
    if r.read_bits(2)? != 3 {
        return Err(invalid("a VC-1 sequence header of a reserved profile"));
    }
    let level = small(&mut r, 3)?;
    if r.read_bits(2)? != 1 {
        return Err(invalid("VC-1 sampling other than 4:2:0"));
    }
    let postproc = (small(&mut r, 3)?, small(&mut r, 5)?);
    let postproc_flag = r.read_bit()?;
    let max_coded_width = bits(&mut r, 12)? * 2 + 2;
    let max_coded_height = bits(&mut r, 12)? * 2 + 2;
    let pulldown = r.read_bit()?;
    let interlace = r.read_bit()?;
    let frame_counter = r.read_bit()?;
    let frame_interpolation = r.read_bit()?;
    if !r.read_bit()? {
        return Err(invalid("a VC-1 sequence header whose reserved bit is 0"));
    }
    let psf = r.read_bit()?;
    let mut s = Sequence {
        level,
        postproc,
        postproc_flag,
        max_coded_width,
        max_coded_height,
        pulldown,
        interlace,
        frame_counter,
        frame_interpolation,
        psf,
        display_size: None,
        aspect_ratio: None,
        sample_aspect_ratio: None,
        frame_rate: None,
        colour: None,
        hrd_buckets: None,
    };
    if r.read_bit()? {
        display_extension(&mut r, &mut s)?;
    }
    if r.read_bit()? {
        let buckets = small(&mut r, 5)?;
        // BIT_RATE_EXPONENT and BUFFER_SIZE_EXPONENT, then each bucket's rate and buffer.
        r.skip_bits(8 + 32 * u64::from(buckets))?;
        s.hrd_buckets = Some(buckets);
    }
    Ok(s)
}

/// The display extension (clause 6.1.14): size, aspect ratio, frame rate and colour.
fn display_extension(r: &mut BitReader<'_>, s: &mut Sequence) -> Result<(), Error> {
    s.display_size = Some((bits(r, 14)? + 1, bits(r, 14)? + 1));
    if r.read_bit()? {
        let code = small(r, 4)?;
        s.aspect_ratio = Some(code);
        s.sample_aspect_ratio = if code == 15 {
            Some((bits(r, 8)? + 1, bits(r, 8)? + 1))
        } else {
            usize::from(code)
                .checked_sub(1)
                .and_then(|i| ASPECT_RATIOS.get(i).copied())
        };
    }
    if r.read_bit()? {
        s.frame_rate = if r.read_bit()? {
            Some((bits(r, 16)? + 1, 32))
        } else {
            let nr = usize::from(small(r, 8)?);
            let dr = usize::from(small(r, 4)?);
            let n = nr.checked_sub(1).and_then(|i| RATE_NUMERATORS.get(i));
            let d = dr.checked_sub(1).and_then(|i| RATE_DENOMINATORS.get(i));
            n.zip(d).map(|(&n, &d)| (n, d))
        };
    }
    if r.read_bit()? {
        s.colour = Some((small(r, 8)?, small(r, 8)?, small(r, 8)?));
    }
    Ok(())
}

/// Reads an entry-point header from `rbdu` (the bytes after its start code, unescaped), which
/// follows `sequence`. Refused if it gives a coded size larger than the sequence's largest
/// (clauses 6.2.13.1 and 6.2.13.2).
pub fn parse_entry_point(rbdu: &[u8], sequence: &Sequence) -> Result<EntryPoint, Error> {
    let mut r = BitReader::new(rbdu);
    let mut e = EntryPoint {
        broken_link: r.read_bit()?,
        closed_entry: r.read_bit()?,
        panscan: r.read_bit()?,
        refdist: r.read_bit()?,
        loop_filter: r.read_bit()?,
        fast_uv_mc: r.read_bit()?,
        extended_mv: r.read_bit()?,
        dquant: small(&mut r, 2)?,
        vstransform: r.read_bit()?,
        overlap: r.read_bit()?,
        quantizer: small(&mut r, 2)?,
        coded_size: None,
        extended_dmv: false,
        range_map_y: None,
        range_map_uv: None,
    };
    if let Some(buckets) = sequence.hrd_buckets {
        r.skip_bits(8 * u64::from(buckets))?; // HRD_FULLNESS
    }
    if r.read_bit()? {
        let size = (bits(&mut r, 12)? * 2 + 2, bits(&mut r, 12)? * 2 + 2);
        if size.0 > sequence.max_coded_width || size.1 > sequence.max_coded_height {
            return Err(invalid(
                "a VC-1 entry point coded larger than its sequence's largest",
            ));
        }
        e.coded_size = Some(size);
    }
    if e.extended_mv {
        e.extended_dmv = r.read_bit()?;
    }
    if r.read_bit()? {
        e.range_map_y = Some(small(&mut r, 3)?);
    }
    if r.read_bit()? {
        e.range_map_uv = Some(small(&mut r, 3)?);
    }
    Ok(e)
}

/// Finds the first sequence header in `data`, a byte stream of start codes (a transport
/// stream's packet, or a container's setup data), with the entry-point header in effect for
/// the first frame after it, if one comes before that frame and reads. None if there's no
/// sequence header; refused if the first one doesn't read.
pub fn find_stream(data: &[u8]) -> Result<Option<Stream>, Error> {
    let units = nal::annex_b(data);
    let mut rest = units
        .iter()
        .skip_while(|u| u.first() != Some(&SEQUENCE_HEADER));
    let Some(header) = rest.next() else {
        return Ok(None);
    };
    let sequence = parse_sequence_header(&nal::rbsp(header.get(1..).unwrap_or_default()))?;
    // The entry point in effect for the first frame: the last before it, as a later one
    // replaces an earlier one's settings (seen in streams that repeat it, though annex G.8
    // doesn't allow that).
    let entry = rest
        .take_while(|u| !matches!(u.first(), Some(&SEQUENCE_HEADER | &FRAME)))
        .filter(|u| u.first() == Some(&ENTRY_POINT))
        .last();
    // A broken entry point doesn't spoil a good sequence header: it's left out, as if absent.
    let entry_point = entry.and_then(|u| {
        parse_entry_point(&nal::rbsp(u.get(1..).unwrap_or_default()), &sequence).ok()
    });
    Ok(Some(Stream {
        sequence,
        entry_point,
    }))
}

/// Whether `start`, the start of an Advanced profile frame as a container stores it, holds an
/// entry-point header: clause 6.2 makes each one a point decoding can start from, and annex G.3
/// puts it right before an I-picture (or a field pair with one). Simple and Main profile
/// streams have no start codes; their containers mark which frames are intra.
pub fn starts_keyframe(start: &[u8]) -> bool {
    start
        .windows(4)
        .any(|w| matches!(w, [0, 0, 1, ENTRY_POINT]))
}

#[cfg(test)]
mod tests;
