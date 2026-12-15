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

/// The object types that start the explicit form of HE-AAC's signal, and HE-AACv2's.
const EXPLICIT_SBR: u8 = 5;
const EXPLICIT_PS: u8 = 29;
/// AAC LC's object type.
const LC: u8 = 2;
/// AAC SSR's object type, whose config reads as LC's.
const SSR: u8 = 3;

/// What an AudioSpecificConfig says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AacConfig {
    /// The audio object type: 2 AAC LC, 23 AAC LD and 39 AAC ELD in the files observed, 3 AAC
    /// SSR in crafted ones. For HE-AAC's explicit form, which starts with 5, the core's type
    /// that follows: 2.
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
    /// Whether the config carries PS's extension at all, whatever [`ps`] it says: only then
    /// does a mono core with SBR and no parametric stereo decode to mono
    /// (`docs/observations/aac-he-signalling.md`).
    ///
    /// [`ps`]: AacConfig::ps
    pub ps_extension: bool,
    /// Whether the config signals SBR (HE-AAC): yes in the explicit forms and when its SBR
    /// extension says so, no when that extension says no, and unknown when it says nothing, as
    /// a stream may then carry SBR in its frames alone ([`sbr_in_frames`]).
    pub sbr: Option<bool>,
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
    /// The frames of 1024 samples the payload holds, one after another: the header's last 2
    /// bits plus 1, as observed (`docs/observations/aac-setup-data.md`).
    pub raw_blocks: u8,
}

/// Reads an AudioSpecificConfig: an `esds` box's decoder-specific info, or Matroska's codec
/// private data.
pub fn parse_audio_specific_config(data: &[u8]) -> Result<AacConfig, Error> {
    read_config(&mut BitReader::new(data), true).map(|(config, _)| config)
}

/// Reads an AudioSpecificConfig from where `r` stands, and the 3 bits after an AAC LC config's
/// channels (0 where it has none). With `extensions`, the SBR and parametric stereo extensions
/// that may follow it are read; without, the reader stops after the config itself (after its
/// program configuration, for channel configuration 0), as LATM's version 0 carries it
/// (`docs/observations/aac-latm.md`).
pub(crate) fn read_config(
    r: &mut BitReader<'_>,
    extensions: bool,
) -> Result<(AacConfig, u8), Error> {
    let mut object_type = read_object_type(r)?;
    let sample_rate = rate(bits(r, 4)?)?;
    let channel_configuration = bits(r, 4)?;
    // The explicit form of HE-AAC: object type 5 (29 for HE-AACv2), the core's rate and
    // channels, the output rate, then the core's own object type.
    let mut explicit_sbr = None;
    let explicit_ps = object_type == EXPLICIT_PS;
    if object_type == EXPLICIT_SBR || explicit_ps {
        explicit_sbr = Some(rate(bits(r, 4)?)?);
        object_type = read_object_type(r)?;
    }
    let mut config = AacConfig {
        object_type,
        sample_rate,
        channel_configuration,
        channels: channels(channel_configuration),
        sbr_sample_rate: explicit_sbr,
        ps: explicit_ps,
        ps_extension: explicit_ps,
        sbr: explicit_sbr.map(|_| true),
    };
    // Only AAC LC configs were observed with anything after the channels: 3 bits always 0, a
    // program configuration if the channel configuration is 0, then the extensions. AAC SSR's
    // (object type 3) is read alike: ffmpeg decodes LC frames under it as under LC's, which
    // in LATM puts the payload after those bits (`docs/observations/aac-latm.md`).
    if !matches!(object_type, LC | SSR) {
        return Ok((config, 0));
    }
    let after = bits(r, 3)?;
    if channel_configuration == 0 {
        let Some(program) = program_config(r)? else {
            return Ok((config, after));
        };
        config.channels = Some(program);
    }
    if !extensions
        || explicit_sbr.is_some()
        || r.bits_left() < 16
        || r.read_bits(11)? != SBR_EXTENSION
        || bits(r, 5)? != 5
    {
        return Ok((config, after));
    }
    let signalled = r.read_bit()?;
    config.sbr = Some(signalled);
    if signalled {
        config.sbr_sample_rate = Some(rate(bits(r, 4)?)?);
        if r.bits_left() >= 12 && r.read_bits(11)? == PS_EXTENSION {
            config.ps = r.read_bit()?;
            config.ps_extension = true;
        }
    }
    Ok((config, after))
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
/// elements (2 channels for a pair, 1 for a single), plus the LFE channels; coupling channel
/// elements give none, as ffprobe counts them (`docs/observations/aac-coupling.md`). None for
/// the forms not observed: a mono or stereo mixdown. Its profile and rate are read past, as
/// ffmpeg decodes whatever they say (`docs/observations/aac-program-config.md`). Afterwards
/// the reader is past the comment, where the extensions start.
fn program_config(r: &mut BitReader<'_>) -> Result<Option<u8>, Error> {
    r.skip_bits(4 + 2 + 4)?; // element tag, profile, rate
    let [front, side, back] = [bits(r, 4)?, bits(r, 4)?, bits(r, 4)?];
    let lfe = bits(r, 2)?;
    let associated = bits(r, 3)?;
    let coupling = bits(r, 4)?;
    if r.read_bit()? || r.read_bit()? {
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
    r.skip_bits(4 * u64::from(lfe) + 4 * u64::from(associated) + 5 * u64::from(coupling))?;
    r.align_to_byte();
    let comment = r.read_bits(8)?;
    r.skip_bits(8 * comment)?;
    // ffmpeg decodes nothing by a program without channels, and ffprobe gives the container's.
    Ok((channels > 0).then_some(channels))
}

/// Fill elements of SBR data, by the extension type that starts their payload: SBR data, and
/// SBR data with a CRC.
const SBR_FILL_TYPES: [u64; 2] = [13, 14];

/// Whether an AAC frame's raw data ends with SBR data, as HE-AAC's mono and stereo frames were
/// observed to: an end element (`111`), followed by up to 7 bits of padding, and right before
/// it a fill element (`110`, a 4-bit count, 8 more bits when that's 15) whose payload, starting
/// with SBR's extension type, ends exactly at the end element. Padding fill elements of other
/// types may come between. The frame's audio data before them isn't read.
pub fn sbr_at_end(raw: &[u8]) -> bool {
    let total = raw.len().saturating_mul(8);
    (0..8).any(|pad| {
        let Some(stop) = total.checked_sub(pad + 3) else {
            return false;
        };
        bits_at(raw, stop, 3) == Some(0b111) && fill_chain_has_sbr(raw, stop)
    })
}

/// Whether a chain of up to 3 fill elements ending at bit `stop` includes SBR data.
fn fill_chain_has_sbr(raw: &[u8], mut stop: usize) -> bool {
    for _ in 0..3 {
        let found = fills_ending_at(raw, stop);
        if found.iter().any(|(_, kind)| SBR_FILL_TYPES.contains(kind)) {
            return true;
        }
        match found.as_slice() {
            [(start, _)] => stop = *start,
            _ => return false,
        }
    }
    false
}

/// The fill elements whose payload ends exactly at bit `stop`: each one's start and the
/// extension type its payload starts with.
fn fills_ending_at(raw: &[u8], stop: usize) -> Vec<(usize, u64)> {
    let mut out = Vec::new();
    for count in 1..270usize {
        let escaped = count >= 15;
        let head = if escaped { 15 } else { 7 };
        let Some(start) = stop.checked_sub(8 * count + head) else {
            break;
        };
        if bits_at(raw, start, 3) != Some(0b110) {
            continue;
        }
        let written = bits_at(raw, start + 3, 4);
        let matches = if escaped {
            written == Some(15) && bits_at(raw, start + 7, 8).map(|e| 14 + e) == Some(count as u64)
        } else {
            written == Some(count as u64)
        };
        if matches && let Some(kind) = bits_at(raw, start + head, 4) {
            out.push((start, kind));
        }
    }
    out
}

/// `n` bits (at most 8) of `data` from bit `at`, most significant first.
fn bits_at(data: &[u8], at: usize, n: usize) -> Option<u64> {
    (at..at + n).try_fold(0, |v, i| {
        let byte = data.get(i / 8)?;
        Some((v << 1) | u64::from((byte >> (7 - i % 8)) & 1))
    })
}

/// How many of a stream's first frames [`sbr_in_frames`] looks at, and needs at least.
pub const SBR_FRAMES: usize = 16;
const SBR_MIN_FRAMES: usize = 8;

/// Whether a stream whose core has `core_channels` channels carries SBR, from its first
/// frames' raw data: yes when at least half end with SBR data (every mono or stereo HE-AAC
/// stream observed had 10 or more of 16), no when at most one in eight does (no plain AAC
/// stream had more than 1 of 16), unknown between, or with fewer than 8 frames. Unknown for
/// more than two channels: their frames put other elements last, so SBR doesn't show there.
pub fn sbr_in_frames<'a>(
    core_channels: u8,
    frames: impl IntoIterator<Item = &'a [u8]>,
) -> Option<bool> {
    if !matches!(core_channels, 1 | 2) {
        return None;
    }
    let (mut n, mut hits) = (0, 0);
    for frame in frames.into_iter().take(SBR_FRAMES) {
        n += 1;
        hits += usize::from(sbr_at_end(frame));
    }
    if n < SBR_MIN_FRAMES {
        return None;
    }
    if 2 * hits >= n {
        Some(true)
    } else if 8 * hits <= n {
        Some(false)
    } else {
        None
    }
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
    r.skip_bits(11)?; // not interpreted
    let raw_blocks = bits(&mut r, 2)? + 1;
    Ok(AdtsHeader {
        id,
        object_type,
        sample_rate,
        channel_configuration,
        channels: channels(channel_configuration),
        frame_length,
        header_size: 7,
        raw_blocks,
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
