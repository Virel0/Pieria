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

/// The object type that starts the explicit form of HE-AAC's signal.
const EXPLICIT_SBR: u8 = 5;

/// What an AudioSpecificConfig says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AacConfig {
    /// The audio object type: 2 AAC LC, 23 AAC LD and 39 AAC ELD in the files observed. For
    /// HE-AAC's explicit form, which starts with 5, the core's type that follows: 2.
    pub object_type: u8,
    /// The core's samples per second. With SBR, the output rate is [`sbr_sample_rate`].
    ///
    /// [`sbr_sample_rate`]: AacConfig::sbr_sample_rate
    pub sample_rate: u32,
    /// The channel configuration as written; 0 means a program configuration in the stream
    /// gives the channels.
    pub channel_configuration: u8,
    /// The core's channels: for the configurations observed (1 to 6, 7 and 12 for 7.1, 11 for
    /// 6.1), or from the program configuration that configuration 0 brings, in the forms
    /// observed.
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
    let mut object_type = read_object_type(&mut r)?;
    let sample_rate = rate(bits(&mut r, 4)?)?;
    let channel_configuration = bits(&mut r, 4)?;
    // The explicit form of HE-AAC: object type 5, the core's rate and channels, the output
    // rate, then the core's own object type.
    let mut explicit_sbr = None;
    if object_type == EXPLICIT_SBR {
        explicit_sbr = Some(rate(bits(&mut r, 4)?)?);
        object_type = read_object_type(&mut r)?;
    }
    let mut config = AacConfig {
        object_type,
        sample_rate,
        channel_configuration,
        channels: channels(channel_configuration),
        sbr_sample_rate: explicit_sbr,
        ps: false,
    };
    // Only AAC LC configs were observed with anything after the channels: 3 bits always 0, a
    // program configuration if the channel configuration is 0, then the extensions.
    if object_type != 2 {
        return Ok(config);
    }
    r.skip_bits(3)?;
    if channel_configuration == 0 {
        let Some(program) = program_config(&mut r, sample_rate)? else {
            return Ok(config);
        };
        config.channels = Some(program);
    }
    if explicit_sbr.is_some()
        || r.bits_left() < 16
        || r.read_bits(11)? != SBR_EXTENSION
        || bits(&mut r, 5)? != 5
    {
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

/// The object type: 5 bits, or 31 and 6 more for types from 32.
fn read_object_type(r: &mut BitReader<'_>) -> Result<u8, Error> {
    let t = bits(r, 5)?;
    if t == 31 {
        return Ok(32 + bits(r, 6)?);
    }
    Ok(t)
}

/// A program configuration's channel count, read as observed: the front, side and back
/// elements (2 channels for a pair, 1 for a single), plus the LFE channels. None for the forms
/// not observed: a mono or stereo mixdown, or coupling channel elements. Afterwards the reader
/// is past the comment, where the extensions start.
fn program_config(r: &mut BitReader<'_>, config_rate: u32) -> Result<Option<u8>, Error> {
    r.skip_bits(4)?; // element tag, always 0
    let profile = bits(r, 2)?;
    let program_rate = rate(bits(r, 4)?)?;
    if profile != 1 || program_rate != config_rate {
        return Err(invalid(
            "a program configuration whose profile or rate differs from its config's",
        ));
    }
    let [front, side, back] = [bits(r, 4)?, bits(r, 4)?, bits(r, 4)?];
    let lfe = bits(r, 2)?;
    let associated = bits(r, 3)?;
    let coupling = bits(r, 4)?;
    if r.read_bit()? || r.read_bit()? || coupling != 0 {
        return Ok(None);
    }
    if r.read_bit()? {
        r.skip_bits(3)?; // matrix mixdown
    }
    let mut channels = lfe;
    for _ in 0..u32::from(front) + u32::from(side) + u32::from(back) {
        let pair = r.read_bit()?;
        r.skip_bits(4)?; // element tag
        channels = channels.saturating_add(if pair { 2 } else { 1 });
    }
    r.skip_bits(4 * u64::from(lfe) + 4 * u64::from(associated))?;
    r.align_to_byte();
    let comment = r.read_bits(8)?;
    r.skip_bits(8 * comment)?;
    Ok(Some(channels))
}

/// Reads the ADTS frame header `data` starts with.
pub fn parse_adts(data: &[u8]) -> Result<AdtsHeader, Error> {
    let mut r = BitReader::new(data);
    if r.read_bits(12)? != 0xFFF {
        return Err(invalid("an ADTS frame without its sync word"));
    }
    let id = r.read_bit()?;
    // Always 0. MPEG audio frames start with the same sync word and set these, so other values
    // are refused rather than read as AAC.
    if r.read_bits(2)? != 0 {
        return Err(Error::Unsupported {
            at: 1,
            what: "an ADTS header with the 2 bits observed clear set, as no file had them",
        });
    }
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
        7 | 12 => Some(8),
        11 => Some(7),
        _ => None,
    }
}

/// A field of at most eight bits.
fn bits(r: &mut BitReader<'_>, n: u32) -> Result<u8, Error> {
    u8::try_from(r.read_bits(n)?).map_err(|_| invalid("a field wider than it can be"))
}

#[cfg(test)]
mod tests;
