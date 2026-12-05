//! AAC's setup data: the AudioSpecificConfig MP4 (inside [`crate::esds`]) and Matroska carry, and
//! the ADTS frame header raw AAC streams and transport streams use. Their layouts were learned by
//! observation, not from the paid standards that define them: `docs/observations/aac-setup-data.md`
//! says what was observed and how each field read here was confirmed. Fields that couldn't be
//! confirmed are read past, not interpreted.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::invalid;

/// Sample rates by the 4-bit index both structures use, each seen in a file at that rate.
pub const SAMPLE_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// The marker of the extension that signals SBR (HE-AAC), and of the one that signals PS
/// (HE-AACv2) after it.
const SBR_EXTENSION: u64 = 0x2B7;
const PS_EXTENSION: u64 = 0x548;

/// What an AudioSpecificConfig says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AacConfig {
    /// The audio object type: 2 AAC LC, 23 AAC LD and 39 AAC ELD in the files observed.
    pub object_type: u8,
    /// The core's samples per second. With SBR, the output rate is [`sbr_sample_rate`].
    ///
    /// [`sbr_sample_rate`]: AacConfig::sbr_sample_rate
    pub sample_rate: u32,
    /// The channel configuration as written; 0 means a program configuration in the stream
    /// gives the channels.
    pub channel_configuration: u8,
    /// The core's channels, for the configurations observed: 1 to 6, and 12 for 7.1.
    pub channels: Option<u8>,
    /// HE-AAC: the output sample rate SBR doubles the core's to, if the config signals SBR.
    pub sbr_sample_rate: Option<u32>,
    /// HE-AACv2: whether parametric stereo makes stereo from a mono core.
    pub ps: bool,
}

/// What an ADTS frame header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdtsHeader {
    /// The bit after the sync word, as written: set in Apple's files, clear in ffmpeg's.
    pub id: bool,
    /// The audio object type, the header's 2-bit profile plus 1: 2 (AAC LC) in every file
    /// observed, including HE-AAC ones, whose headers describe the core.
    pub object_type: u8,
    /// The core's samples per second.
    pub sample_rate: u32,
    /// The channel configuration as written; 0 means a program configuration follows.
    pub channel_configuration: u8,
    /// The core's channels, for the configurations observed.
    pub channels: Option<u8>,
    /// The frame's size in bytes, header included.
    pub frame_length: usize,
    /// The header's size in bytes: the frame's payload starts here.
    pub header_size: usize,
}

/// Reads an AudioSpecificConfig: an `esds` box's decoder-specific info, or Matroska's codec
/// private data.
pub fn parse_audio_specific_config(data: &[u8]) -> Result<AacConfig, Error> {
    let mut r = BitReader::new(data);
    let mut object_type = bits(&mut r, 5)?;
    if object_type == 31 {
        object_type = 32 + bits(&mut r, 6)?;
    }
    let sample_rate = rate(bits(&mut r, 4)?)?;
    let channel_configuration = bits(&mut r, 4)?;
    let mut config = AacConfig {
        object_type,
        sample_rate,
        channel_configuration,
        channels: channels(channel_configuration),
        sbr_sample_rate: None,
        ps: false,
    };
    // Only AAC LC configs were observed with anything after the channels: 3 bits always 0, then,
    // unless a program configuration follows, the extensions.
    if object_type != 2 || channel_configuration == 0 {
        return Ok(config);
    }
    r.skip_bits(3)?;
    if r.bits_left() < 16 || r.read_bits(11)? != SBR_EXTENSION || bits(&mut r, 5)? != 5 {
        return Ok(config);
    }
    if r.read_bit()? {
        config.sbr_sample_rate = Some(rate(bits(&mut r, 4)?)?);
        if r.bits_left() >= 12 && r.read_bits(11)? == PS_EXTENSION {
            config.ps = r.read_bit()?;
        }
    }
    Ok(config)
}

/// Reads the ADTS frame header `data` starts with.
pub fn parse_adts(data: &[u8]) -> Result<AdtsHeader, Error> {
    let mut r = BitReader::new(data);
    if r.read_bits(12)? != 0xFFF {
        return Err(invalid("an ADTS frame without its sync word"));
    }
    let id = r.read_bit()?;
    r.skip_bits(2)?; // always 0
    if !r.read_bit()? {
        return Err(Error::Unsupported {
            at: 1,
            what: "an ADTS header with the bit observed set clear, as no file had it",
        });
    }
    let object_type = bits(&mut r, 2)? + 1;
    let sample_rate = rate(bits(&mut r, 4)?)?;
    r.skip_bits(1)?; // always 0
    let channel_configuration = bits(&mut r, 3)?;
    r.skip_bits(4)?; // not interpreted
    let frame_length = usize::try_from(r.read_bits(13)?).unwrap_or(0);
    if frame_length < 7 {
        return Err(invalid("an ADTS frame shorter than its header"));
    }
    Ok(AdtsHeader {
        id,
        object_type,
        sample_rate,
        channel_configuration,
        channels: channels(channel_configuration),
        frame_length,
        header_size: 7,
    })
}

/// The sample rate an index stands for; the others weren't observed.
fn rate(index: u8) -> Result<u32, Error> {
    SAMPLE_RATES
        .get(usize::from(index))
        .copied()
        .ok_or(Error::Unsupported {
            at: 0,
            what: "an AAC sample rate index not observed",
        })
}

/// The channels a configuration stands for, among those observed.
fn channels(configuration: u8) -> Option<u8> {
    match configuration {
        1..=6 => Some(configuration),
        12 => Some(8),
        _ => None,
    }
}

/// A field of at most eight bits.
fn bits(r: &mut BitReader<'_>, n: u32) -> Result<u8, Error> {
    u8::try_from(r.read_bits(n)?).map_err(|_| invalid("a field wider than it can be"))
}

#[cfg(test)]
mod tests;
