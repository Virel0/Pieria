//! The lossless frame's headers (ETSI TS 102 114, 8.3): the common header (table 8-1), each
//! channel set's sub-header (table 8-4) and the navigation index (8.4.2), each checked by its
//! CRC (annex B).

use pieria_core::Error;

use crate::bits::Bits;

/// The sync word a lossless frame starts with.
pub(crate) const SYNC: u32 = 0x41A2_9547;
/// The most channels in a channel set (a 4-bit count).
pub(crate) const SET_CHANNELS: usize = 16;
/// The most samples per channel a frame may hold: the longest extension substream frame
/// (table 7-2's `nuExSSFrameDurationCode`, 512 × 8).
pub(crate) const MAX_FRAME: usize = 4096;
/// The most samples in a segment for one frequency band (8.3.1).
const MAX_SEGMENT: usize = 512;

/// Sample rates by `sFreqIndex` (table 8-5).
const RATES: [u32; 16] = [
    8_000, 16_000, 32_000, 64_000, 128_000, 22_050, 44_100, 88_200, 176_400, 352_800, 12_000,
    24_000, 48_000, 96_000, 192_000, 384_000,
];

/// What the common header says (table 8-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Common {
    /// The header's bytes, sync word to CRC.
    pub(crate) size: usize,
    /// The frame's bytes.
    pub(crate) frame_size: usize,
    /// Channel sets, 1 to 16.
    pub(crate) sets: usize,
    /// Segments in the frame.
    pub(crate) segments: usize,
    /// Samples in a segment, per channel.
    pub(crate) segment_samples: usize,
    /// The width of every size in the navigation index.
    pub(crate) size_bits: u32,
    /// Where band data carry CRCs (table 8-2).
    pub(crate) band_crcs: u8,
    /// Whether band 0 is split into MSB and LSB parts.
    pub(crate) scalable_lsbs: bool,
    /// The width of each channel set's channel mask.
    pub(crate) mask_bits: u32,
    /// The fixed width of the LSB part, or 0 where it varies.
    pub(crate) fixed_lsb_width: u32,
}

/// CRC-CCITT as annex B gives it: polynomial x^16 + x^12 + x^5 + 1, starting from 0xFFFF. Over
/// a range that ends with its own CRC word, it is 0.
pub(crate) fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0xFFFF, |crc, &byte| {
        (0..8).fold(crc ^ (u16::from(byte) << 8), |c, _| {
            if c & 0x8000 != 0 {
                (c << 1) ^ 0x1021
            } else {
                c << 1
            }
        })
    })
}

/// Checks the CRC word that ends `data`, a header of `size` bytes from its start (`skip` bytes
/// in, past what the CRC doesn't cover).
fn check(data: &[u8], skip: usize, size: usize) -> Result<(), Error> {
    let covered = data.get(skip..size).ok_or(Error::Truncated {
        at: data.len() as u64,
    })?;
    if crc16(covered) != 0 {
        return Err(Error::Invalid {
            at: skip as u64,
            what: "a DTS-HD lossless header whose CRC doesn't match",
        });
    }
    Ok(())
}

impl Common {
    /// Reads the common header `data` starts with.
    pub(crate) fn read(data: &[u8]) -> Result<Self, Error> {
        let mut r = Bits::new(data);
        if r.read(32)? != SYNC {
            return Err(r.invalid("a DTS-HD lossless frame without its sync word"));
        }
        let version = r.read(4)?;
        let size = r.read(8)? as usize + 1;
        let frame_bits = r.read(5)? + 1;
        let frame_size = r.read(frame_bits)? as usize + 1;
        let sets = r.read(4)? as usize + 1;
        let segments = 1usize << r.read(4)?;
        let segment_samples = 1usize << r.read(4)?;
        let size_bits = r.read(5)? + 1;
        let band_crcs = r.read(2)? as u8;
        let scalable_lsbs = r.flag()?;
        let mask_bits = r.read(5)? + 1;
        let fixed_lsb_width = if scalable_lsbs { r.read(4)? } else { 0 };
        if r.position() + 16 > size * 8 {
            return Err(r.invalid("a DTS-HD lossless header shorter than its fields"));
        }
        // The CRC first, so that only a header that passes it is refused for its version.
        check(data, 4, size)?;
        if version != 0 {
            return Err(r.unsupported("a DTS-HD lossless frame of a later syntax version"));
        }
        if segment_samples > MAX_SEGMENT || segments * segment_samples > MAX_FRAME {
            return Err(r.invalid("a DTS-HD lossless frame longer than the format allows"));
        }
        if frame_size < size {
            return Err(r.invalid("a DTS-HD lossless frame shorter than its header"));
        }
        Ok(Self {
            size,
            frame_size,
            sets,
            segments,
            segment_samples,
            size_bits,
            band_crcs,
            scalable_lsbs,
            mask_bits,
            fixed_lsb_width,
        })
    }
}

/// The coding parameters of one frequency band of a channel set (table 8-4): band 0's only, as
/// extension bands are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Band {
    /// Each pair's decorrelation coefficient, 0 where the pair isn't decorrelated.
    pub(crate) pair_coefficients: [i8; SET_CHANNELS / 2],
    /// Where each coded channel goes, if pairwise decorrelation reordered them.
    pub(crate) order: Option<[u8; SET_CHANNELS]>,
    /// Each channel's adaptive prediction order, 0 to 15.
    pub(crate) adaptive: [u8; SET_CHANNELS],
    /// Each channel's fixed prediction order, 0 to 3, where its adaptive order is 0.
    pub(crate) fixed: [u8; SET_CHANNELS],
    /// Each channel's quantized reflection coefficient indexes, `adaptive` of them.
    pub(crate) reflection: [[i8; 15]; SET_CHANNELS],
    /// The LSB part's bytes in each segment.
    pub(crate) lsb_size: usize,
    /// Each channel's LSB width (`pnScalableLSBs`).
    pub(crate) lsb_widths: [u8; SET_CHANNELS],
    /// Each channel's bits dropped at authoring (`pnBitWidthAdjPerCh`).
    pub(crate) width_adjust: [u8; SET_CHANNELS],
}

/// A channel set's sub-header (table 8-4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChannelSet {
    /// The sub-header's bytes.
    pub(crate) size: usize,
    /// Channels, 1 to 16.
    pub(crate) channels: usize,
    /// Which channels carry the residual over the lossy core (bit clear) rather than the
    /// original audio (bit set), channel 0 in the lowest bit.
    pub(crate) original: u16,
    /// The source's resolution, and the width it is stored at, in bits.
    pub(crate) resolution: u32,
    /// The width samples are stored at.
    pub(crate) width: u32,
    /// The sample rate.
    pub(crate) sample_rate: u32,
    /// Whether this is a primary channel set.
    pub(crate) primary: bool,
    /// Whether the encoder downmixed this set's channels into the sets below it, which the
    /// decoder undoes.
    pub(crate) downmix_embedded: bool,
    /// Whether the set belongs to the hierarchy of downmixes.
    pub(crate) hierarchical: bool,
    /// The downmix coefficient codes, 9 bits each, row by row.
    pub(crate) downmix: Vec<u16>,
    /// The speakers its channels feed, as table 6-22 bits, in channel order by bit.
    pub(crate) mask: u32,
    /// The width of the coding parameters' `ABIT` fields.
    pub(crate) abit_bits: u32,
    /// Band 0's coding parameters.
    pub(crate) band: Band,
}

/// What reading a sub-header needs from the frame and the sets before it.
pub(crate) struct Context<'a> {
    pub(crate) common: &'a Common,
    /// Whether each channel feeds one speaker (`bOne2OneMapChannels2Speakers`).
    pub(crate) one_to_one: bool,
    /// The sets read so far.
    pub(crate) before: &'a [ChannelSet],
}

pub(crate) mod set;

/// The sample rate of the first channel set of the lossless frame `data` starts with, once the
/// common header's and that sub-header's CRCs pass: the rate a lossy core under it must come
/// out at.
pub(crate) fn first_rate(data: &[u8]) -> Option<u32> {
    let common = Common::read(data).ok()?;
    let set = data.get(common.size..)?;
    let mut r = Bits::new(set);
    let size = r.read(10).ok()? as usize + 1;
    check(set, 0, size).ok()?;
    let channels = r.read(4).ok()? + 1;
    r.skip(channels as usize + 10).ok()?;
    RATES.get(r.read(4).ok()? as usize).copied()
}

/// Reads the navigation index at the start of `data` (8.4.2): each segment's size for each
/// channel set, band 0 only, and gives them by segment then set, with the index's bytes.
pub(crate) fn navigation(
    data: &[u8],
    common: &Common,
    sizes: &mut Vec<usize>,
) -> Result<usize, Error> {
    let mut r = Bits::new(data);
    sizes.clear();
    for _ in 0..common.segments * common.sets {
        sizes.push(r.read(common.size_bits)? as usize + 1);
    }
    let len = r.position().div_ceil(8) + 2;
    check(data, 0, len)?;
    Ok(len)
}
