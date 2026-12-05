//! DTS: the core frame's header (ETSI TS 102 114 v1.6.1, 5.3 and 5.4.2), MP4's `ddts` box
//! (annex E.2.2.3), speaker masks (table 7-10), and a frame's core and DTS-HD extension substream
//! together ([`describe`]). The extension substream itself is [`crate::dts_hd`]'s.
//!
//! Only the 16-bit big-endian form the specification defines is read, which is how MP4, Matroska
//! and transport streams carry DTS.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::dts_hd::{self, DtsHdSubstream, components};
use crate::invalid;

/// The sync word a core frame starts with.
pub const CORE_SYNC: u32 = 0x7FFE_8001;

/// Speaker locations in the bit order of `nuSpkrActivityMask` and `ddts`'s `ChannelLayout`
/// (tables 7-10 and E-5).
pub mod speaker {
    /// Centre.
    pub const C: u16 = 0x0001;
    /// Left and right, a pair.
    pub const LR: u16 = 0x0002;
    /// Left and right surround, a pair.
    pub const LS_RS: u16 = 0x0004;
    /// Low-frequency effects.
    pub const LFE1: u16 = 0x0008;
    /// Centre surround.
    pub const CS: u16 = 0x0010;
    /// Left and right height in front, a pair.
    pub const LH_RH: u16 = 0x0020;
    /// Left and right surround in the rear, a pair.
    pub const LSR_RSR: u16 = 0x0040;
    /// Centre height in front.
    pub const CH: u16 = 0x0080;
    /// Overhead.
    pub const OH: u16 = 0x0100;
    /// Left and right centre, a pair.
    pub const LC_RC: u16 = 0x0200;
    /// Left and right wide, a pair.
    pub const LW_RW: u16 = 0x0400;
    /// Left and right surround on the side, a pair.
    pub const LSS_RSS: u16 = 0x0800;
    /// A second low-frequency effects channel.
    pub const LFE2: u16 = 0x1000;
    /// Left and right height on the side, a pair.
    pub const LHS_RHS: u16 = 0x2000;
    /// Centre height in the rear.
    pub const CHR: u16 = 0x4000;
    /// Left and right height in the rear, a pair.
    pub const LHR_RHR: u16 = 0x8000;
    /// The locations that stand for two speakers.
    pub const PAIRS: u16 =
        LR | LS_RS | LH_RH | LSR_RSR | LC_RC | LW_RW | LSS_RSS | LHS_RHS | LHR_RHR;
}

/// How many speakers a [`speaker`] mask stands for, pairs counting twice.
pub fn speaker_count(mask: u16) -> u32 {
    mask.count_ones() + (mask & speaker::PAIRS).count_ones()
}

/// Channels by `AMODE`, 0 to 15 (table 5-4); higher codes are user defined.
const AMODE_CHANNELS: [u32; 16] = [1, 2, 2, 2, 2, 3, 3, 4, 4, 5, 6, 6, 6, 7, 8, 8];

/// Sample rates by `SFREQ` (table 5-5); 0 marks the invalid codes.
const CORE_RATES: [u32; 16] = [
    0, 8_000, 16_000, 32_000, 0, 0, 11_025, 22_050, 44_100, 0, 0, 12_000, 24_000, 48_000, 0, 0,
];

/// Target bit rates in kbit/s by `RATE` (table 5-7), 1411.2 rounded down; 29 is "open".
const CORE_BIT_RATES: [u32; 25] = [
    32, 56, 64, 96, 112, 128, 192, 224, 256, 320, 384, 448, 512, 576, 640, 768, 960, 1024, 1152,
    1280, 1344, 1408, 1411, 1472, 1536,
];

/// What a core frame's header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtsCore {
    /// False for a termination frame, which ends a stream short.
    pub normal: bool,
    /// PCM samples per channel the frame codes.
    pub samples: u32,
    /// The frame's size in bytes, any extensions in it included.
    pub size: usize,
    /// The channel arrangement, `AMODE` (table 5-4).
    pub amode: u8,
    /// Channels, the LFE channel included; `None` for user-defined arrangements.
    pub channels: Option<u32>,
    /// Whether there is a low-frequency effects channel.
    pub lfe: bool,
    /// The core's samples per second.
    pub sample_rate: u32,
    /// The target bit rate in kbit/s; `None` for the open rate.
    pub bit_rate: Option<u32>,
    /// The extension in the core frame, if any: 0 XCH (6.1), 2 X96 (96 kHz), 6 XXCH.
    pub extension: Option<u8>,
    /// The source's bits per sample, 16, 20 or 24; `None` for an invalid code.
    pub source_bits: Option<u8>,
    /// Whether the surrounds were mastered in DTS ES format.
    pub es: bool,
}

/// What a `ddts` box holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtsConfig {
    /// The highest sample rate in the stream.
    pub sample_rate: u32,
    /// The peak bit rate in bits per second, 0 if unknown.
    pub max_bit_rate: u32,
    /// The average bit rate in bits per second.
    pub avg_bit_rate: u32,
    /// Bits per rendered sample, 16 or 24.
    pub sample_depth: u8,
    /// Samples per access unit: 512, 1024, 2048 or 4096.
    pub frame_duration: u32,
    /// Which core and extensions the stream has (table E-2), 0 if not listed.
    pub stream_construction: u8,
    /// Whether the core has an LFE channel.
    pub core_lfe: bool,
    /// The core's layout (table E-3), 31 to use `channel_layout`.
    pub core_layout: u8,
    /// A core access unit's size in bytes, 0 without a core.
    pub core_size: u16,
    /// Whether an embedded stereo downmix is present.
    pub stereo_downmix: bool,
    /// Special properties when `channel_layout` is 0 (table E-4): 2 Lt/Rt, 3 headphones.
    pub representation_type: u8,
    /// The channels in the whole stream, as a [`speaker`] mask.
    pub channel_layout: u16,
    /// Whether the stream has more than one audio asset.
    pub multi_asset: bool,
}

/// What a DTS frame holds: its core, its extension substream, or both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DtsFrame {
    /// The core frame's header, if the frame starts with one.
    pub core: Option<DtsCore>,
    /// The extension substream after it, or the frame's only part.
    pub substream: Option<DtsHdSubstream>,
}

/// The kinds of DTS a frame's parts add up to, by the components the specification defines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DtsKind {
    /// A core only.
    Core,
    /// A core with a channel extension (XCH or XXCH), or mastered as DTS ES.
    Es,
    /// A core with the 96 kHz frequency extension (X96).
    Core96,
    /// DTS-HD with lossy extensions only (XBR, X96 or XXCH in the extension substream).
    HdHighResolution,
    /// DTS-HD with the lossless extension (XLL).
    HdMasterAudio,
    /// DTS-HD's low bit rate coding (LBR) alone.
    Express,
}

impl DtsFrame {
    /// Which kind of DTS the frame is.
    pub fn kind(&self) -> DtsKind {
        let mask = self
            .substream
            .as_ref()
            .map_or(0, |s| s.assets.iter().fold(0, |m, a| m | a.components));
        let lossy = components::XBR | components::X96 | components::XXCH;
        if mask & components::XLL != 0 {
            DtsKind::HdMasterAudio
        } else if mask & lossy != 0 {
            DtsKind::HdHighResolution
        } else if mask & components::LBR != 0 && self.core.is_none() {
            DtsKind::Express
        } else {
            match self.core {
                Some(c) if c.extension == Some(2) => DtsKind::Core96,
                Some(c) if c.es || matches!(c.extension, Some(0 | 6)) => DtsKind::Es,
                _ => DtsKind::Core,
            }
        }
    }

    /// The frame's whole size in bytes.
    pub fn size(&self) -> usize {
        let core = self.core.map_or(0, |c| c.size);
        core.saturating_add(self.substream.as_ref().map_or(0, |s| s.size))
    }
}

/// Reads the DTS frame `data` starts with: a core frame, a core frame followed by an extension
/// substream, or an extension substream alone.
pub fn describe(data: &[u8]) -> Result<DtsFrame, Error> {
    let sync = data.first_chunk::<4>().ok_or(Error::Truncated { at: 0 })?;
    if u32::from_be_bytes(*sync) == dts_hd::SUBSTREAM_SYNC {
        let substream = Some(dts_hd::parse_substream(data)?);
        return Ok(DtsFrame {
            core: None,
            substream,
        });
    }
    let core = parse_core(data)?;
    let rest = data.get(core.size..).unwrap_or_default();
    let substream = match rest.first_chunk::<4>() {
        Some(s) if u32::from_be_bytes(*s) == dts_hd::SUBSTREAM_SYNC => {
            Some(dts_hd::parse_substream(rest)?)
        }
        _ => None,
    };
    Ok(DtsFrame {
        core: Some(core),
        substream,
    })
}

/// Reads a core frame's header (table 5-1).
pub fn parse_core(data: &[u8]) -> Result<DtsCore, Error> {
    let mut r = BitReader::new(data);
    if r.read_bits(32)? != u64::from(CORE_SYNC) {
        return Err(invalid("a DTS frame without its sync word"));
    }
    let normal = r.read_bit()?;
    r.skip_bits(5)?; // SHORT
    let crc_present = r.read_bit()?;
    let blocks = small(&mut r, 7)? + 1;
    let size = small(&mut r, 14)? + 1;
    if blocks < 6 || size < 96 {
        return Err(invalid("a DTS frame shorter than the specification allows"));
    }
    let amode = byte(&mut r, 6)?;
    let sample_rate = *CORE_RATES
        .get(usize::from(byte(&mut r, 4)?))
        .filter(|&&rate| rate != 0)
        .ok_or(invalid(
            "a DTS sample rate code the specification calls invalid",
        ))?;
    let bit_rate = match byte(&mut r, 5)? {
        29 => None,
        code => Some(*CORE_BIT_RATES.get(usize::from(code)).ok_or(invalid(
            "a DTS bit rate code the specification calls invalid",
        ))?),
    };
    r.skip_bits(1 + 1 + 1 + 1 + 1)?; // FixedBit, DYNF, TIMEF, AUXF, HDCD
    let extension_id = byte(&mut r, 3)?;
    let extension = r.read_bit()?.then_some(extension_id);
    r.skip_bits(1)?; // ASPF
    let lff = byte(&mut r, 2)?;
    if lff == 3 {
        return Err(invalid("a DTS LFE flag the specification calls invalid"));
    }
    r.skip_bits(1)?; // HFLAG
    if crc_present {
        r.skip_bits(16)?;
    }
    r.skip_bits(1 + 4 + 2)?; // FILTS, VERNUM, CHIST
    let (source_bits, es) = match byte(&mut r, 3)? {
        0 => (Some(16), false),
        1 => (Some(16), true),
        2 => (Some(20), false),
        3 => (Some(20), true),
        6 => (Some(24), false),
        5 => (Some(24), true),
        _ => (None, false),
    };
    let lfe = lff != 0;
    Ok(DtsCore {
        normal,
        samples: blocks * 32,
        size: usize::try_from(size).unwrap_or(usize::MAX),
        amode,
        channels: AMODE_CHANNELS
            .get(usize::from(amode))
            .map(|&c| c + u32::from(lfe)),
        lfe,
        sample_rate,
        bit_rate,
        extension,
        source_bits,
        es,
    })
}

/// Reads a `ddts` box's body (E.2.2.3).
pub fn parse_ddts(data: &[u8]) -> Result<DtsConfig, Error> {
    let mut r = BitReader::new(data);
    let sample_rate = small(&mut r, 32)?;
    let (max_bit_rate, avg_bit_rate) = (small(&mut r, 32)?, small(&mut r, 32)?);
    let sample_depth = byte(&mut r, 8)?;
    let frame_duration = 512 << r.read_bits(2)?;
    Ok(DtsConfig {
        sample_rate,
        max_bit_rate,
        avg_bit_rate,
        sample_depth,
        frame_duration: u32::try_from(frame_duration).unwrap_or(0),
        stream_construction: byte(&mut r, 5)?,
        core_lfe: r.read_bit()?,
        core_layout: byte(&mut r, 6)?,
        core_size: u16::try_from(r.read_bits(14)?).unwrap_or(0),
        stereo_downmix: r.read_bit()?,
        representation_type: byte(&mut r, 3)?,
        channel_layout: u16::try_from(r.read_bits(16)?).unwrap_or(0),
        multi_asset: r.read_bit()?,
    })
}

/// A field of at most 32 bits.
pub(crate) fn small(r: &mut BitReader<'_>, n: u32) -> Result<u32, Error> {
    u32::try_from(r.read_bits(n)?).map_err(|_| invalid("a field wider than it can be"))
}

/// A field of at most eight bits.
pub(crate) fn byte(r: &mut BitReader<'_>, n: u32) -> Result<u8, Error> {
    u8::try_from(r.read_bits(n)?).map_err(|_| invalid("a field wider than it can be"))
}

#[cfg(test)]
mod tests;
