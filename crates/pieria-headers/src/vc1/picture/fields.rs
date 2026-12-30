//! Interlaced field pictures as a decoder that reads them takes them (clause 9.1.1, tables 85 to
//! 89): what a frame's two fields share, each field's own header, and their slices' headers.

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

use super::{Coding, PictureHeader, PictureType, SliceHeader, layers, shift_left};
use crate::invalid;

/// What the two field pictures of a frame share: the fields of table 85 before the first
/// field's own header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FieldFrame {
    /// `FPTYPE`: the first and the second field's type (table 105).
    pub kinds: [PictureType; 2],
    /// `TFF`: the first field is the top one; true where not coded.
    pub tff: bool,
    /// `RNDCTRL`.
    pub rounding: bool,
    /// `REFDIST`, 0 where not coded: the frames between this one and its reference frame.
    pub refdist: u8,
    /// `BFRACTION` as its row of table 40, where the fields are B or BI.
    pub bfraction: u8,
    /// These fields' length in bits: where the first field's own header starts.
    pub header_bits: u64,
}

/// What a field picture's header has besides a frame's (tables 87 to 89).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FieldHeader {
    /// Whether the field is its frame's second.
    pub second: bool,
    /// Whether it is the bottom field: the frame's odd lines.
    pub bottom: bool,
    /// `NUMREF`: the field refers to two fields; always so in a B field, each way.
    pub two_references: bool,
    /// `REFFIELD`, where one field is referred to: it is the second most recent.
    pub second_reference: bool,
    /// `REFDIST` of the field's frame.
    pub refdist: u8,
    /// Intensity compensation of the top reference field and of the bottom one: each one's
    /// scale and shift (`INTCOMPFIELD`, `LUMSCALE1` to `LUMSHIFT2`).
    pub intensity: [Option<(u8, u8)>; 2],
}

/// Reads what the two field pictures of the frame in `rbdu` share: an Advanced profile frame's
/// bytes after its start code, unescaped. Refused: a frame that isn't coded as two fields, a
/// `REFDIST` above 16, and a reserved `BFRACTION`.
pub fn parse_field_frame(rbdu: &[u8], c: &Coding) -> Result<FieldFrame, Error> {
    layers::fields::frame(&mut BitReader::new(rbdu), c)
}

/// Reads one field's own header, which starts at bit `at` of `rbdu`: for the first field the
/// frame's bytes, `at` being `frame`'s `header_bits`; for the `second` the bytes after the
/// field start code, unescaped, `at` 0. Its bitplanes have a field's macroblocks
/// ([`Coding::field_macroblocks`]) and `limits` bound them. Its `header_bits` count from the
/// start of `rbdu`.
pub fn parse_field(
    rbdu: &[u8],
    at: u64,
    c: &Coding,
    frame: &FieldFrame,
    second: bool,
    limits: &Limits,
) -> Result<PictureHeader, Error> {
    let c = c.of_field();
    let (cols, rows) = c.macroblocks();
    limits.allocation(u64::from(cols) * u64::from(rows), 0)?;
    let mut r = BitReader::new(rbdu);
    r.skip_bits(at)?;
    let mut h = layers::fields::field(&mut r, &c, frame, second)?;
    h.header_bits = r.position();
    Ok(h)
}

/// Reads the header of a slice of a field picture from `rbdu`, as [`parse_slice`] does for a
/// frame's. Rows count through both fields (clause 9.1.2): the second field's first row is the
/// first field's last plus one, and a slice may not start there, as the field start code does.
/// The picture header a slice repeats is the frame's shared fields and then its own field's.
pub fn parse_field_slice(
    rbdu: &[u8],
    c: &Coding,
    after: u16,
    limits: &Limits,
) -> Result<SliceHeader, Error> {
    let mut r = BitReader::new(rbdu);
    let address = u16::try_from(r.read_bits(9)?).map_err(|_| invalid("a slice address"))?;
    let rows = c.field_macroblocks().1;
    if address == 0 || u32::from(address) >= rows * 2 || u32::from(address) == rows {
        return Err(invalid("a VC-1 slice address outside its field"));
    }
    if address <= after {
        return Err(invalid("a VC-1 slice not below the slice before"));
    }
    let picture = if r.read_bit()? {
        let at = usize::try_from(r.position() / 8).unwrap_or(usize::MAX);
        let shifted = shift_left(rbdu.get(at..).unwrap_or_default(), r.position() % 8);
        let frame = parse_field_frame(&shifted, c)?;
        let second = u32::from(address) > rows;
        let h = parse_field(&shifted, frame.header_bits, c, &frame, second, limits)?;
        r.skip_bits(h.header_bits)?;
        Some(h)
    } else {
        None
    };
    Ok(SliceHeader {
        address,
        picture,
        header_bits: r.position(),
    })
}
