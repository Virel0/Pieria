//! The display management data (`vdr_dm_data_payload`, US 10,701,399 B2 tables A-3-1 and
//! A-3-2): its fixed fields read and written, its extension blocks and anything after them
//! copied as bits.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::bits::{BitWriter, RawBits};
use super::{Tail, invalid};

/// The most extension blocks the display management data may hold (ETSI GS CCM 001, 6.2.2).
const MAX_EXT_BLOCKS: u64 = 254;

/// The display management data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dm {
    /// `affected_dm_metadata_id`.
    pub affected_dm_metadata_id: u64,
    /// `current_dm_metadata_id`.
    pub current_dm_metadata_id: u64,
    /// `scene_refresh_flag`.
    pub scene_refresh_flag: u64,
    /// `YCCtoRGB_coef0` to `8`, in 1/8192.
    pub ycc_to_rgb: [i16; 9],
    /// `YCCtoRGB_offset0` to `2`, in 1/2^28.
    pub ycc_to_rgb_offset: [u32; 3],
    /// `RGBtoLMS_coef0` to `8`, in 1/16384.
    pub rgb_to_lms: [i16; 9],
    /// `signal_eotf`.
    pub signal_eotf: u16,
    /// `signal_eotf_param0` and `1`.
    pub signal_eotf_params: [u16; 2],
    /// `signal_eotf_param2`.
    pub signal_eotf_param2: u32,
    /// `signal_bit_depth`, 5 bits.
    pub signal_bit_depth: u8,
    /// `signal_color_space`, 2 bits: 0 YCbCr.
    pub signal_color_space: u8,
    /// `signal_chroma_format`, 2 bits.
    pub signal_chroma_format: u8,
    /// `signal_full_range_flag`, 2 bits.
    pub signal_full_range_flag: u8,
    /// `source_min_PQ`, 12 bits.
    pub source_min_pq: u16,
    /// `source_max_PQ`, 12 bits.
    pub source_max_pq: u16,
    /// `source_diagonal`, 10 bits.
    pub source_diagonal: u16,
    /// The extension blocks, in order.
    pub ext_blocks: Vec<ExtBlock>,
}

/// One display management extension block: its level and its payload, copied unread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtBlock {
    /// `ext_block_level`.
    pub level: u8,
    /// The payload: `ext_block_length` bytes' worth of bits.
    pub payload: RawBits,
}

pub(super) fn read(r: &mut BitReader<'_>) -> Result<Dm, Error> {
    let mut dm = Dm {
        affected_dm_metadata_id: r.read_ue()?,
        current_dm_metadata_id: r.read_ue()?,
        scene_refresh_flag: r.read_ue()?,
        ycc_to_rgb: [0; 9],
        ycc_to_rgb_offset: [0; 3],
        rgb_to_lms: [0; 9],
        signal_eotf: 0,
        signal_eotf_params: [0; 2],
        signal_eotf_param2: 0,
        signal_bit_depth: 0,
        signal_color_space: 0,
        signal_chroma_format: 0,
        signal_full_range_flag: 0,
        source_min_pq: 0,
        source_max_pq: 0,
        source_diagonal: 0,
        ext_blocks: Vec::new(),
    };
    for c in &mut dm.ycc_to_rgb {
        *c = signed16(r.read_bits(16)?);
    }
    for o in &mut dm.ycc_to_rgb_offset {
        *o = u32::try_from(r.read_bits(32)?).unwrap_or(0);
    }
    for c in &mut dm.rgb_to_lms {
        *c = signed16(r.read_bits(16)?);
    }
    let mut field = |n: u32| r.read_bits(n).map(|v| u16::try_from(v).unwrap_or(0));
    dm.signal_eotf = field(16)?;
    dm.signal_eotf_params = [field(16)?, field(16)?];
    dm.signal_eotf_param2 = u32::try_from(r.read_bits(32)?).unwrap_or(0);
    let mut field = |n: u32| r.read_bits(n).map(|v| u8::try_from(v).unwrap_or(0));
    dm.signal_bit_depth = field(5)?;
    dm.signal_color_space = field(2)?;
    dm.signal_chroma_format = field(2)?;
    dm.signal_full_range_flag = field(2)?;
    let mut field = |n: u32| r.read_bits(n).map(|v| u16::try_from(v).unwrap_or(0));
    dm.source_min_pq = field(12)?;
    dm.source_max_pq = field(12)?;
    dm.source_diagonal = field(10)?;
    let count = r.read_ue()?;
    if count > MAX_EXT_BLOCKS {
        return Err(invalid("more than 254 display management extension blocks"));
    }
    if count > 0 {
        alignment(r)?;
    }
    for _ in 0..count {
        let length = r.read_ue()?;
        let level = u8::try_from(r.read_bits(8)?).unwrap_or(0);
        let bits = length.checked_mul(8).ok_or(Error::Truncated { at: 0 })?;
        dm.ext_blocks.push(ExtBlock {
            level,
            payload: RawBits::read(r, bits)?,
        });
    }
    Ok(dm)
}

pub(super) fn write(w: &mut BitWriter, dm: &Dm) {
    w.ue(dm.affected_dm_metadata_id);
    w.ue(dm.current_dm_metadata_id);
    w.ue(dm.scene_refresh_flag);
    for c in dm.ycc_to_rgb {
        w.put(u64::from(c.cast_unsigned()), 16);
    }
    for o in dm.ycc_to_rgb_offset {
        w.put(u64::from(o), 32);
    }
    for c in dm.rgb_to_lms {
        w.put(u64::from(c.cast_unsigned()), 16);
    }
    w.put(u64::from(dm.signal_eotf), 16);
    for p in dm.signal_eotf_params {
        w.put(u64::from(p), 16);
    }
    w.put(u64::from(dm.signal_eotf_param2), 32);
    w.put(u64::from(dm.signal_bit_depth), 5);
    w.put(u64::from(dm.signal_color_space), 2);
    w.put(u64::from(dm.signal_chroma_format), 2);
    w.put(u64::from(dm.signal_full_range_flag), 2);
    w.put(u64::from(dm.source_min_pq), 12);
    w.put(u64::from(dm.source_max_pq), 12);
    w.put(u64::from(dm.source_diagonal), 10);
    w.ue(u64::try_from(dm.ext_blocks.len()).unwrap_or(0));
    if !dm.ext_blocks.is_empty() {
        w.align();
    }
    for b in &dm.ext_blocks {
        w.ue(b.payload.len() / 8);
        w.put(u64::from(b.level), 8);
        w.raw(&b.payload);
    }
}

/// The bits left before the CRC, kept with where in its byte the first one sat.
pub(super) fn read_tail(r: &mut BitReader<'_>) -> Result<Tail, Error> {
    let phase = u8::try_from(r.position() % 8).unwrap_or(0);
    let bits = RawBits::read(r, r.bits_left())?;
    Ok(Tail { bits, phase })
}

/// Writes the tail. What it holds was laid out for the byte position it started at, so it can
/// only be copied to the same position within a byte; a tail of alignment zeros alone is
/// rewritten as the alignment the new position needs.
pub(super) fn write_tail(w: &mut BitWriter, tail: &Tail) -> Result<(), Error> {
    if tail.bits.is_zero() && tail.bits.len() < 8 {
        w.align();
        return Ok(());
    }
    if w.len_bits() % 8 != u64::from(tail.phase) {
        return Err(super::unsupported(
            "Dolby Vision metadata after the display management data that can't be moved",
        ));
    }
    w.raw(&tail.bits);
    Ok(())
}

/// Zero bits to the next byte boundary; a one is refused.
fn alignment(r: &mut BitReader<'_>) -> Result<(), Error> {
    while !r.is_byte_aligned() {
        if r.read_bit()? {
            return Err(invalid("an alignment bit that isn't zero"));
        }
    }
    Ok(())
}

fn signed16(v: u64) -> i16 {
    u16::try_from(v).unwrap_or(0).cast_signed()
}
