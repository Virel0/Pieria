//! VC-1's picture headers, as a decoder that reads no picture layer itself takes them (VA-API):
//! the progressive picture layer of every profile (SMPTE ST 421:2013, clause 7.1.1, tables 16 to
//! 24), the Advanced profile's interlaced frame pictures (9.1.1, tables 82 to 84), its slice
//! header (7.1.2, table 26), and the bitplanes in them (8.7). [`parse_picture`] refuses
//! interlaced field pictures, as the decoders that take its values do; a decoder that reads
//! them takes the pair's shared fields with [`parse_field_frame`] and each field's header with
//! [`parse_field`] (tables 85 to 89). A picture past its data is refused. Where the macroblock
//! layer starts is kept: a decoder is handed the picture from there.

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

use super::bitplane::{self, Plane};
use super::{EntryPoint, Profile, Sequence, SimpleMain};
use crate::invalid;

mod fields;
mod layers;

pub use fields::{FieldFrame, FieldHeader, parse_field, parse_field_frame, parse_field_slice};

/// What reading a picture header depends on: the sequence's and entry point's flags (or a
/// Simple or Main stream's `STRUCT_C`), and the coded size the pictures have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Coding {
    /// The profile.
    pub profile: Profile,
    /// The coded width and height in samples.
    pub size: (u32, u32),
    /// `INTERLACE`, `PULLDOWN`, `PSF`, `TFCNTRFLAG` and `POSTPROCFLAG` (Advanced).
    pub interlace: bool,
    /// `PULLDOWN`.
    pub pulldown: bool,
    /// `PSF`.
    pub psf: bool,
    /// `TFCNTRFLAG`.
    pub frame_counter: bool,
    /// `POSTPROCFLAG`.
    pub postproc_flag: bool,
    /// `FINTERPFLAG`.
    pub frame_interpolation: bool,
    /// `MULTIRES` (Simple and Main).
    pub multires: bool,
    /// `RANGERED` (Main).
    pub range_reduction: bool,
    /// `MAXBFRAMES` (Simple and Main).
    pub max_b_frames: u8,
    /// `SYNCMARKER` (Simple and Main).
    pub sync_marker: bool,
    /// `PANSCAN_FLAG` (Advanced).
    pub panscan: bool,
    /// `REFDIST_FLAG` (Advanced).
    pub refdist: bool,
    /// `LOOPFILTER`.
    pub loop_filter: bool,
    /// `FASTUVMC`.
    pub fast_uv_mc: bool,
    /// `EXTENDED_MV`.
    pub extended_mv: bool,
    /// `EXTENDED_DMV` (Advanced).
    pub extended_dmv: bool,
    /// `DQUANT`.
    pub dquant: u8,
    /// `VSTRANSFORM`.
    pub vstransform: bool,
    /// `OVERLAP`.
    pub overlap: bool,
    /// `QUANTIZER`.
    pub quantizer: u8,
    /// A Simple or Main stream whose `Reserved6` is 0: one made before the standard.
    pub early: bool,
}

impl Coding {
    /// The coding an Advanced profile picture after `sequence` and `entry` has: the entry
    /// point's coded size, else the sequence's largest (figure 12).
    pub fn advanced(sequence: &Sequence, entry: &EntryPoint) -> Self {
        let size = entry
            .coded_size
            .unwrap_or((sequence.max_coded_width, sequence.max_coded_height));
        Self {
            profile: Profile::Advanced,
            size,
            interlace: sequence.interlace,
            pulldown: sequence.pulldown,
            psf: sequence.psf,
            frame_counter: sequence.frame_counter,
            postproc_flag: sequence.postproc_flag,
            frame_interpolation: sequence.frame_interpolation,
            panscan: entry.panscan,
            refdist: entry.refdist,
            loop_filter: entry.loop_filter,
            fast_uv_mc: entry.fast_uv_mc,
            extended_mv: entry.extended_mv,
            extended_dmv: entry.extended_dmv,
            dquant: entry.dquant,
            vstransform: entry.vstransform,
            overlap: entry.overlap,
            quantizer: entry.quantizer,
            ..Self::default()
        }
    }

    /// The coding of a Simple or Main stream of `STRUCT_C` `m` whose pictures are `width` by
    /// `height`, as its container gives the size (annex J.1.3 and J.1.4).
    pub fn simple_main(m: &SimpleMain, width: u32, height: u32) -> Self {
        Self {
            profile: m.profile,
            size: (width, height),
            frame_interpolation: m.frame_interpolation,
            multires: m.multires,
            range_reduction: m.range_reduction,
            max_b_frames: m.max_b_frames,
            sync_marker: m.sync_marker,
            loop_filter: m.loop_filter,
            fast_uv_mc: m.fast_uv_mc,
            extended_mv: m.extended_mv,
            dquant: m.dquant,
            vstransform: m.vstransform,
            overlap: m.overlap,
            quantizer: m.quantizer,
            early: !m.reserved6,
            ..Self::default()
        }
    }

    /// The picture's macroblocks across and down, a part one counting whole (5.2.2).
    pub fn macroblocks(&self) -> (u32, u32) {
        (self.size.0.div_ceil(16), self.size.1.div_ceil(16))
    }

    /// The macroblocks across and down one field of an interlaced field picture, which has
    /// every other line of the frame.
    pub fn field_macroblocks(&self) -> (u32, u32) {
        (
            self.size.0.div_ceil(16),
            self.size.1.div_ceil(2).div_ceil(16),
        )
    }

    /// The coding as one field's header is read with: the height that of a field's whole
    /// macroblocks, so that its bitplanes have a field's rows.
    pub(super) fn of_field(&self) -> Self {
        Self {
            size: (self.size.0, self.field_macroblocks().1 * 16),
            ..*self
        }
    }
}

/// A picture's type (`PTYPE`, tables 33 to 35).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PictureType {
    /// Intra.
    #[default]
    I,
    /// Predicted from the anchor before it.
    P,
    /// Predicted from the anchors on both sides; never a reference.
    B,
    /// A B picture coded intra; never a reference.
    Bi,
    /// A P picture identical to its reference, with no data: in the Advanced profile coded so,
    /// in the Simple and Main profiles a picture of one byte or none (7.1.1.4).
    Skipped,
}

/// How a frame is coded (`FCM`, table 41). [`parse_picture`] refuses interlaced field
/// pictures; [`parse_field`] reads them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FrameCoding {
    /// A progressive frame.
    #[default]
    Progressive,
    /// An interlaced frame, its macroblocks frame or field coded.
    FrameInterlace,
    /// An interlaced frame coded as two field pictures.
    FieldInterlace,
}

/// A motion vector mode (`MVMODE` and `MVMODE2`, tables 46 to 50), numbered as VA-API's
/// `VAMvModeVC1` numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MvMode {
    /// 1-MV at quarter-sample precision.
    #[default]
    OneMv = 0,
    /// 1-MV at half-sample precision, bicubic.
    HalfPel = 1,
    /// 1-MV at half-sample precision, bilinear.
    HalfPelBilinear = 2,
    /// 1-MV or 4-MV for each macroblock.
    Mixed = 3,
    /// Intensity compensation, with the mode in `MVMODE2`.
    IntensityCompensation = 4,
}

/// The macroblock quantization fields (`VOPDQUANT`, table 24, clause 7.1.1.31).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Dquant {
    /// Whether the quantizer may vary in the picture (`DQUANT_InFrame`). With `DQUANT` 2 it
    /// always may, on the four edges, as `DQPROFILE` 0 says for `DQUANT` 1.
    pub in_frame: bool,
    /// `DQPROFILE`: 0 the four edges, 1 two edges, 2 one edge, 3 any macroblock.
    pub profile: u8,
    /// `DQSBEDGE`, the one edge.
    pub single_edge: u8,
    /// `DQDBEDGE`, the two edges.
    pub double_edge: u8,
    /// `DQBILEVEL`.
    pub bilevel: bool,
    /// `ALTPQUANT`, from `PQDIFF` or `ABSPQ`; 0 where none is coded.
    pub alt_pquant: u8,
}

/// The bitplanes a picture header holds (8.7), each where its picture type has it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Planes {
    /// `FIELDTX`, interlaced frame I and BI pictures.
    pub fieldtx: Option<Plane>,
    /// `ACPRED`, Advanced I and BI pictures.
    pub acpred: Option<Plane>,
    /// `OVERFLAGS`, Advanced I and BI pictures where `CONDOVER` is 11b.
    pub overflags: Option<Plane>,
    /// `MVTYPEMB`, P pictures of Mixed-MV.
    pub mvtypemb: Option<Plane>,
    /// `DIRECTMB`, B pictures.
    pub directmb: Option<Plane>,
    /// `SKIPMB`, P and B pictures.
    pub skipmb: Option<Plane>,
    /// `FORWARDMB`, B field pictures.
    pub forwardmb: Option<Plane>,
}

/// A picture header's fields as a decoder takes them; those a picture type lacks keep their
/// defaults.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PictureHeader {
    /// `FCM`.
    pub fcm: FrameCoding,
    /// `PTYPE`, BI in Main pictures from `BFRACTION`.
    pub kind: PictureType,
    /// `TFF`, true where not coded.
    pub tff: bool,
    /// `RNDCTRL`.
    pub rounding: bool,
    /// `RANGEREDFRM`.
    pub range_reduced: bool,
    /// `RESPIC`.
    pub respic: u8,
    /// `POSTPROC`.
    pub postproc: u8,
    /// `PQINDEX`.
    pub pqindex: u8,
    /// `PQUANT`, from `PQINDEX` by table 36 where the quantizer is implicit.
    pub pquant: u8,
    /// `HALFQP`.
    pub halfqp: bool,
    /// Whether the picture's quantizer is uniform: as `PQINDEX` says (implicit), as
    /// `PQUANTIZER` says (explicit), or as `QUANTIZER` fixes it.
    pub uniform: bool,
    /// `BFRACTION` as its row of table 40, 0 to 22, 22 being 1111111b.
    pub bfraction: u8,
    /// `MVRANGE` and `DMVRANGE`, 0 to 3, by the length of their codes.
    pub mvrange: u8,
    /// `DMVRANGE`.
    pub dmvrange: u8,
    /// `MVMODE`.
    pub mv_mode: MvMode,
    /// `MVMODE2`, where `MVMODE` is intensity compensation.
    pub mv_mode2: MvMode,
    /// `LUMSCALE` and `LUMSHIFT`, where intensity compensation is on.
    pub intensity: Option<(u8, u8)>,
    /// `4MVSWITCH`.
    pub four_mv_switch: bool,
    /// `CONDOVER` as its code's value: 0 (0b), 2 (10b) or 3 (11b).
    pub condover: u8,
    /// `MVTAB` or `IMVTAB`, `CBPTAB` or `ICBPTAB`, `MBMODETAB`, `2MVBPTAB` and `4MVBPTAB`.
    pub mvtab: u8,
    /// `CBPTAB` or `ICBPTAB`.
    pub cbptab: u8,
    /// `MBMODETAB`.
    pub mbmodetab: u8,
    /// `2MVBPTAB`.
    pub two_mv_bp_tab: u8,
    /// `4MVBPTAB`.
    pub four_mv_bp_tab: u8,
    /// `TTMBF` and `TTFRM`.
    pub ttmbf: bool,
    /// `TTFRM`.
    pub ttfrm: u8,
    /// `TRANSACFRM`, `TRANSACFRM2` (I and BI) and `TRANSDCTAB`.
    pub transacfrm: u8,
    /// `TRANSACFRM2`.
    pub transacfrm2: u8,
    /// `TRANSDCTAB`.
    pub transdctab: bool,
    /// `VOPDQUANT`.
    pub dquant: Dquant,
    /// The bitplanes.
    pub planes: Planes,
    /// What a field picture's header has besides; None for a frame's.
    pub field: Option<FieldHeader>,
    /// The header's length in bits from the start of the data read: where the macroblock layer
    /// starts.
    pub header_bits: u64,
}

/// A slice header (table 26).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceHeader {
    /// `SLICE_ADDR`: the macroblock row the slice starts at, 1 to 511.
    pub address: u16,
    /// The picture header it repeats, if `PIC_HEADER_FLAG` is set.
    pub picture: Option<PictureHeader>,
    /// The header's length in bits, the repeated picture header's included.
    pub header_bits: u64,
}

/// Reads a picture header from `rbdu`: an Advanced profile frame's bytes after its start code,
/// unescaped, or a Simple or Main profile frame as stored (a skipped picture where it is one
/// byte long or none). `limits` bound its bitplanes. Refused: an interlaced field picture, a
/// reserved `PQINDEX` or `DQUANT`, and a header longer than the data.
pub fn parse_picture(rbdu: &[u8], c: &Coding, limits: &Limits) -> Result<PictureHeader, Error> {
    let (cols, rows) = c.macroblocks();
    limits.allocation(u64::from(cols) * u64::from(rows), 0)?;
    let mut r = BitReader::new(rbdu);
    let mut h = PictureHeader {
        tff: true,
        ..PictureHeader::default()
    };
    if c.profile == Profile::Advanced {
        layers::advanced(&mut r, c, &mut h)?;
    } else if rbdu.len() <= 1 {
        h.kind = PictureType::Skipped;
    } else {
        layers::simple_main(&mut r, c, &mut h)?;
    }
    h.header_bits = r.position();
    Ok(h)
}

/// Whether the picture in `rbdu` (as [`parse_picture`] takes it) is shown before the anchor
/// decoded just before it: a B or BI picture, or a pair of field pictures of those types, which
/// [`parse_picture`] refuses (the upper four of `FPTYPE`'s eight codes).
pub fn is_shown_early(rbdu: &[u8], c: &Coding) -> Result<bool, Error> {
    let mut r = BitReader::new(rbdu);
    let kind = if c.profile == Profile::Advanced {
        if c.interlace && layers::ones(&mut r, 2)? == 2 {
            return r.read_bit();
        }
        layers::frame_type(&mut r)?
    } else if rbdu.len() <= 1 {
        PictureType::Skipped
    } else {
        let mut h = PictureHeader::default();
        layers::simple_main_type(&mut r, c, &mut h)?;
        h.kind
    };
    Ok(matches!(kind, PictureType::B | PictureType::Bi))
}

/// Reads a slice header from `rbdu`, a slice's bytes after its start code, unescaped, in an
/// Advanced profile picture of `c`, after a slice (or the picture's first BDU, at row 0) that
/// starts at macroblock row `after`. Refused: a `SLICE_ADDR` of 0 (reserved), past the
/// picture's rows, or not past `after`, and a repeated picture header that doesn't read. A slice
/// holds one or more whole rows, and its rows run up to the next slice's (clause 7.1.2), so
/// each slice starts below the one before; refusing any other before its repeated header is
/// read bounds the headers read in a picture by its rows.
pub fn parse_slice(
    rbdu: &[u8],
    c: &Coding,
    after: u16,
    limits: &Limits,
) -> Result<SliceHeader, Error> {
    let mut r = BitReader::new(rbdu);
    let address = u16::try_from(r.read_bits(9)?).map_err(|_| invalid("a slice address"))?;
    if address == 0 || u32::from(address) >= c.macroblocks().1 {
        return Err(invalid("a VC-1 slice address outside its picture"));
    }
    if address <= after {
        return Err(invalid("a VC-1 slice not below the slice before"));
    }
    let picture = if r.read_bit()? {
        let at = usize::try_from(r.position() / 8).unwrap_or(usize::MAX);
        // The repeated header starts at bit 10: read it from a copy shifted to a byte.
        let shifted = shift_left(rbdu.get(at..).unwrap_or_default(), r.position() % 8);
        let h = parse_picture(&shifted, c, limits)?;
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

/// `data` moved `bits` (below 8) bits towards its start.
fn shift_left(data: &[u8], bits: u64) -> Vec<u8> {
    let s = u32::try_from(bits % 8).unwrap_or(0);
    if s == 0 {
        return data.to_vec();
    }
    let next = data.iter().skip(1).copied().chain(std::iter::once(0));
    data.iter()
        .zip(next)
        .map(|(&a, b)| (a << s) | (b >> (8 - s)))
        .collect()
}

/// Reads a bitplane of the picture's macroblocks.
fn plane(r: &mut BitReader<'_>, c: &Coding) -> Result<Plane, Error> {
    let (cols, rows) = c.macroblocks();
    let cols = usize::try_from(cols).map_err(|_| invalid("a picture too wide"))?;
    let rows = usize::try_from(rows).map_err(|_| invalid("a picture too tall"))?;
    bitplane::read(r, cols, rows)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod field_tests;
