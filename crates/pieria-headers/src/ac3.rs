//! AC-3: the sync frame's header (ETSI TS 102 366 v1.4.1, 4.3.1 and 4.3.2), the `dac3` box MP4
//! carries (annex F.4), and channel locations shared with E-AC-3 ([`crate::eac3`]).
//!
//! A sync frame starts with the sync word 0x0B77, and its bit stream identification, `bsid`,
//! sits in the top five bits of its sixth byte in both formats: 8 or less is AC-3, 11 to 16 is
//! E-AC-3.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::eac3::{Eac3Frame, parse_eac3_frame};
use crate::invalid;

/// The sync word every frame starts with.
pub const SYNC_WORD: u16 = 0x0B77;

/// Sample rates by `fscod` (tables 4.1 and E.1.2); 3 is reserved.
pub const SAMPLE_RATES: [u32; 3] = [48_000, 44_100, 32_000];

/// Nominal bit rates in kbit/s by half the frame size code (table 4.13), which is also the
/// `dac3` box's bit rate code (F.4).
pub const BIT_RATES: [u32; 19] = [
    32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640,
];

/// Channel locations in the bit order of E-AC-3's `chanmap` (table E.1.4), first in the top bit.
pub mod location {
    /// Left.
    pub const L: u16 = 1 << 15;
    /// Centre.
    pub const C: u16 = 1 << 14;
    /// Right.
    pub const R: u16 = 1 << 13;
    /// Left surround.
    pub const LS: u16 = 1 << 12;
    /// Right surround.
    pub const RS: u16 = 1 << 11;
    /// Left and right centre, a pair.
    pub const LC_RC: u16 = 1 << 10;
    /// Left and right rear surround, a pair.
    pub const LRS_RRS: u16 = 1 << 9;
    /// Centre surround.
    pub const CS: u16 = 1 << 8;
    /// Top surround.
    pub const TS: u16 = 1 << 7;
    /// Left and right surround direct, a pair.
    pub const LSD_RSD: u16 = 1 << 6;
    /// Left and right wide, a pair.
    pub const LW_RW: u16 = 1 << 5;
    /// Left and right vertical height, a pair.
    pub const VHL_VHR: u16 = 1 << 4;
    /// Centre vertical height.
    pub const VHC: u16 = 1 << 3;
    /// Left and right top surround, a pair.
    pub const LTS_RTS: u16 = 1 << 2;
    /// A second low-frequency effects channel.
    pub const LFE2: u16 = 1 << 1;
    /// Low-frequency effects.
    pub const LFE: u16 = 1;
    /// The locations that stand for two channels.
    pub const PAIRS: u16 = LC_RC | LRS_RRS | LSD_RSD | LW_RW | VHL_VHR | LTS_RTS;
}

/// One sync frame's header, AC-3 or E-AC-3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncFrame {
    /// An AC-3 frame.
    Ac3(Ac3Frame),
    /// An E-AC-3 frame.
    Eac3(Eac3Frame),
}

impl SyncFrame {
    /// The frame's size in bytes, which is where the next one starts.
    pub fn size(&self) -> usize {
        match self {
            Self::Ac3(f) => f.size,
            Self::Eac3(f) => f.size,
        }
    }
}

/// What an AC-3 sync frame's header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ac3Frame {
    /// Samples per second.
    pub sample_rate: u32,
    /// The nominal bit rate in kbit/s.
    pub bit_rate: u32,
    /// The frame's size in bytes.
    pub size: usize,
    /// The bit stream identification: 8, or 6 for the alternate syntax of annex D.
    pub bsid: u8,
    /// The service type: 0 main audio, 1 music and effects, 2 visually impaired… (table 4.2).
    pub bsmod: u8,
    /// The audio coding mode: 0 dual mono, 1 mono, 2 stereo… 7 3/2 (table 4.3).
    pub acmod: u8,
    /// Whether there is a low-frequency effects channel.
    pub lfe: bool,
}

impl Ac3Frame {
    /// The channel locations, as a [`location`] mask.
    pub fn locations(&self) -> u16 {
        locations(self.acmod, self.lfe)
    }
}

/// What a `dac3` box holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ac3Config {
    /// Samples per second.
    pub sample_rate: u32,
    /// As in the stream.
    pub bsid: u8,
    /// As in the stream.
    pub bsmod: u8,
    /// As in the stream.
    pub acmod: u8,
    /// As in the stream.
    pub lfe: bool,
    /// The nominal bit rate in kbit/s.
    pub bit_rate: u32,
}

impl Ac3Config {
    /// The channel locations, as a [`location`] mask.
    pub fn locations(&self) -> u16 {
        locations(self.acmod, self.lfe)
    }
}

/// Reads the header of the sync frame `data` starts with, AC-3 or E-AC-3.
pub fn parse_syncframe(data: &[u8]) -> Result<SyncFrame, Error> {
    let head = data.first_chunk::<6>().ok_or(Error::Truncated { at: 0 })?;
    if u16::from_be_bytes([head[0], head[1]]) != SYNC_WORD {
        return Err(invalid("an AC-3 frame without its sync word"));
    }
    match head[5] >> 3 {
        0..=8 => parse_ac3_frame(data).map(SyncFrame::Ac3),
        11..=16 => parse_eac3_frame(data).map(SyncFrame::Eac3),
        _ => Err(Error::Unsupported {
            at: 5,
            what: "an AC-3 bit stream version decoders mute",
        }),
    }
}

/// Reads an AC-3 sync frame's header (4.3.1 and 4.3.2, as far as `lfeon`).
fn parse_ac3_frame(data: &[u8]) -> Result<Ac3Frame, Error> {
    let mut r = BitReader::new(data);
    r.skip_bits(16 + 16)?; // syncword, crc1
    let sample_rate = sample_rate(field(&mut r, 2)?)?;
    let code = field(&mut r, 6)?;
    let bit_rate = *BIT_RATES
        .get(usize::from(code >> 1))
        .ok_or(invalid("an AC-3 frame size code out of range"))?;
    // Table 4.13 in 16-bit words: twice the rate at 48 kHz, three times at 32 kHz, and at
    // 44.1 kHz the rate scaled from 48 kHz, plus a word in every other code.
    let words = match sample_rate {
        48_000 => 2 * bit_rate,
        32_000 => 3 * bit_rate,
        _ => bit_rate * 960 / 441 + u32::from(code & 1),
    };
    let bsid = field(&mut r, 5)?;
    let bsmod = field(&mut r, 3)?;
    let acmod = field(&mut r, 3)?;
    r.skip_bits(mix_levels(acmod))?; // cmixlev, surmixlev, dsurmod
    let lfe = r.read_bit()?;
    Ok(Ac3Frame {
        sample_rate,
        bit_rate,
        size: usize::try_from(words * 2).unwrap_or(usize::MAX),
        bsid,
        bsmod,
        acmod,
        lfe,
    })
}

/// Reads a `dac3` box's body (F.4).
pub fn parse_dac3(data: &[u8]) -> Result<Ac3Config, Error> {
    let mut r = BitReader::new(data);
    let sample_rate = sample_rate(field(&mut r, 2)?)?;
    let (bsid, bsmod, acmod) = (field(&mut r, 5)?, field(&mut r, 3)?, field(&mut r, 3)?);
    let lfe = r.read_bit()?;
    let bit_rate = *BIT_RATES
        .get(usize::from(field(&mut r, 5)?))
        .ok_or(invalid("an AC-3 bit rate code out of range"))?;
    Ok(Ac3Config {
        sample_rate,
        bsid,
        bsmod,
        acmod,
        lfe,
        bit_rate,
    })
}

/// The channel locations of an audio coding mode (table 4.3) and the LFE flag, as a
/// [`location`] mask. Dual mono's two channels are given as left and right, and 2/1's and
/// 3/1's single surround as centre surround.
pub fn locations(acmod: u8, lfe: bool) -> u16 {
    use location::{C, CS, L, LFE, LS, R, RS};
    let main = match acmod {
        1 => C,
        0 | 2 => L | R,
        3 => L | C | R,
        4 => L | R | CS,
        5 => L | C | R | CS,
        6 => L | R | LS | RS,
        _ => L | C | R | LS | RS,
    };
    if lfe { main | LFE } else { main }
}

/// How many channels a [`location`] mask stands for, pairs counting twice.
pub fn channel_count(locations: u16) -> u32 {
    locations.count_ones() + (locations & location::PAIRS).count_ones()
}

/// The sample rate `fscod` stands for.
pub(crate) fn sample_rate(fscod: u8) -> Result<u32, Error> {
    SAMPLE_RATES
        .get(usize::from(fscod))
        .copied()
        .ok_or(Error::Unsupported {
            at: 0,
            what: "an AC-3 sample rate code the specification reserves",
        })
}

/// The bits of `cmixlev`, `surmixlev` and `dsurmod` an audio coding mode has (4.3.2).
fn mix_levels(acmod: u8) -> u64 {
    let centre = acmod & 1 != 0 && acmod != 1;
    let surround = acmod & 4 != 0;
    2 * (u64::from(centre) + u64::from(surround) + u64::from(acmod == 2))
}

/// A field of at most eight bits.
pub(crate) fn field(r: &mut BitReader<'_>, n: u32) -> Result<u8, Error> {
    u8::try_from(r.read_bits(n)?).map_err(|_| invalid("a field wider than it can be"))
}

#[cfg(test)]
mod tests;
