//! AAC in LATM, the multiplex DVB broadcasts carry it in (transport stream type 0x11), and its
//! LOAS sync layer: each LOAS frame is a sync word, a length and one AudioMuxElement, whose
//! StreamMuxConfig (in the element, or given apart) holds the stream's AudioSpecificConfig and
//! how its payloads are framed. The layout was learned by observation, not from the paid
//! standard that defines it: `docs/observations/aac-latm.md` records what was observed and
//! how each rule was confirmed against ffmpeg's decoder. What ffmpeg refuses is refused:
//! several programs or layers, audioMuxVersionA 1, frame length types other than 0 and 1, and
//! an element with more than 256 bits after its first payload, as several subframes make it.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::aac::{AacConfig, read_config};
use crate::invalid;

/// The 11-bit sync word that starts a LOAS frame.
pub const LOAS_SYNC: u16 = 0x2B7;

/// The bytes of a LOAS frame's header: the sync word and a 13-bit length.
pub const LOAS_HEADER: usize = 3;

/// The most bits that may follow a payload in its element, as ffmpeg's decoder allows: more,
/// and the element is refused.
const MAX_AFTER_PAYLOAD: u64 = 256;

/// A LOAS frame: its AudioMuxElement, and the frame's whole size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoasFrame<'a> {
    /// The AudioMuxElement, its config present in it.
    pub element: &'a [u8],
    /// The frame's size in bytes, header included.
    pub len: usize,
}

/// Reads the LOAS frame `data` starts with. A frame cut short is [`Error::Truncated`].
pub fn parse_loas(data: &[u8]) -> Result<LoasFrame<'_>, Error> {
    let [a, b, c, ..] = *data else {
        return Err(Error::Truncated {
            at: data.len() as u64,
        });
    };
    if (u16::from(a) << 3) | u16::from(b >> 5) != LOAS_SYNC {
        return Err(invalid("a LOAS frame without its sync word"));
    }
    let len = LOAS_HEADER + ((usize::from(b & 0x1F) << 8) | usize::from(c));
    let element = data.get(LOAS_HEADER..len).ok_or(Error::Truncated {
        at: data.len() as u64,
    })?;
    Ok(LoasFrame { element, len })
}

/// What [`scan_loas`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scan<'a> {
    /// A frame, after `skipped` bytes that start none.
    Frame {
        /// The bytes before it.
        skipped: usize,
        /// The frame.
        frame: LoasFrame<'a>,
    },
    /// No frame yet: the first `skipped` bytes start none, and what follows them needs more
    /// data to tell.
    More {
        /// The bytes that start no frame.
        skipped: usize,
    },
}

/// The next LOAS frame in `data`. A frame at its start is taken as it is when `synced`, as
/// when it follows the frame before; any other is taken only when another sync word follows
/// it, or the data's `end` does, so that a sync word that turns up in damaged data isn't taken
/// for a frame. Bytes that start no frame are stepped over one at a time.
pub fn scan_loas(data: &[u8], synced: bool, end: bool) -> Scan<'_> {
    let mut at = 0;
    while let Some(rest) = data.get(at..) {
        if rest.len() < LOAS_HEADER {
            break;
        }
        let frame = match parse_loas(rest) {
            Ok(frame) => frame,
            Err(Error::Truncated { .. }) if !end => return Scan::More { skipped: at },
            Err(_) => {
                at += 1;
                continue;
            }
        };
        if synced && at == 0 {
            return Scan::Frame { skipped: 0, frame };
        }
        match rest.get(frame.len..frame.len + 2) {
            Some([a, b]) if (u16::from(*a) << 3) | u16::from(b >> 5) == LOAS_SYNC => {
                return Scan::Frame { skipped: at, frame };
            }
            None if end => return Scan::Frame { skipped: at, frame },
            None if !end => return Scan::More { skipped: at },
            _ => at += 1,
        }
    }
    let skipped = if end { data.len() } else { at };
    Scan::More { skipped }
}

/// The elements of the LOAS frames `data` holds, as [`scan_loas`] finds them one after
/// another, the first and each after damage confirmed by the sync word after it.
pub fn loas_elements(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = data;
    let mut synced = false;
    std::iter::from_fn(move || match scan_loas(rest, synced, true) {
        Scan::Frame { skipped, frame } => {
            rest = rest.get(skipped + frame.len..).unwrap_or_default();
            synced = true;
            Some(frame.element)
        }
        Scan::More { .. } => None,
    })
}

/// The StreamMuxConfig an in-band `element` carries, if it carries one that reads.
pub fn element_config(element: &[u8]) -> Option<StreamMuxConfig> {
    let mut r = BitReader::new(element);
    match r.read_bit() {
        Ok(false) => read_stream_mux_config(&mut r).ok(),
        _ => None,
    }
}

/// How many different configs [`stream_config`] keeps while it looks for one repeated.
const KEPT: usize = 8;

/// A stream's config among its in-band `elements`: the first that a later one repeats, so that
/// a config damaged in one element isn't taken for the stream's, or else the first that
/// reads.
pub fn stream_config<'a>(elements: impl IntoIterator<Item = &'a [u8]>) -> Option<StreamMuxConfig> {
    let mut seen: Vec<StreamMuxConfig> = Vec::new();
    for config in elements.into_iter().filter_map(element_config) {
        if seen.contains(&config) {
            return Some(config);
        }
        if seen.len() < KEPT {
            seen.push(config);
        }
    }
    seen.first().copied()
}

/// The WAVEFORMATEX format tag ffmpeg writes for LATM in Matroska's `A_MS/ACM` tracks
/// (`docs/observations/aac-latm.md`).
pub const WAVE_FORMAT_LATM: u16 = 0x1602;

/// The bytes after a WAVEFORMATEX's 18 (Microsoft's layout: the format tag first, the extra
/// bytes' count last, little-endian) if its format tag is [`WAVE_FORMAT_LATM`]: the
/// AudioSpecificConfig ffmpeg puts there, perhaps none. None for another tag.
pub fn wave_format_config(private: &[u8]) -> Option<&[u8]> {
    let (head, extra) = private.split_at_checked(18)?;
    let tag = u16::from_le_bytes([*head.first()?, *head.get(1)?]);
    let count = usize::from(u16::from_le_bytes([*head.get(16)?, *head.get(17)?]));
    (tag == WAVE_FORMAT_LATM).then(|| extra.get(..count).unwrap_or(extra))
}

/// What a StreamMuxConfig says, as ffmpeg's decoder takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamMuxConfig {
    /// The audioMuxVersion: 0 or 1.
    pub version: u8,
    /// The AudioSpecificConfig. Version 0 carries no SBR or parametric stereo extension after
    /// it.
    pub audio: AacConfig,
    /// Frame length type 1's frame length, in bytes; None for type 0, where each payload's
    /// length comes before it.
    pub frame_length: Option<u16>,
}

impl StreamMuxConfig {
    /// The config of a stream whose AudioSpecificConfig, `audio`, comes apart from it, as
    /// Matroska's `A_MS/ACM` tracks carry it: version 0, frame length type 0, and SBR's rate
    /// as ffmpeg decodes LATM.
    pub fn from_audio(audio: AacConfig) -> Self {
        Self {
            version: 0,
            audio,
            frame_length: None,
        }
    }
}

/// Reads a StreamMuxConfig given apart from the elements (muxConfigPresent 0), as `data`.
pub fn parse_stream_mux_config(data: &[u8]) -> Result<StreamMuxConfig, Error> {
    read_stream_mux_config(&mut BitReader::new(data))
}

/// Reads a StreamMuxConfig from where `r` stands.
fn read_stream_mux_config(r: &mut BitReader<'_>) -> Result<StreamMuxConfig, Error> {
    let version = u8::from(r.read_bit()?);
    if version == 1 && r.read_bit()? {
        return Err(unsupported("LATM's audioMuxVersionA 1"));
    }
    if version == 1 {
        latm_value(r)?; // taraBufferFullness
    }
    // allStreamsSameTimeFraming, read alike either way, and the subframes past the first:
    // only the first payload is read, as ffmpeg reads it, and the element is refused when the
    // others make more than 256 bits after it.
    r.skip_bits(7)?;
    if r.read_bits(4)? != 0 || r.read_bits(3)? != 0 {
        return Err(unsupported("LATM with more than one program or layer"));
    }
    let audio = read_audio(r, version)?;
    let frame_length = match r.read_bits(3)? {
        0 => {
            r.skip_bits(8)?; // latmBufferFullness
            None
        }
        1 => Some(u16::try_from(r.read_bits(9)?).unwrap_or_default()),
        _ => return Err(unsupported("a LATM frame length type other than 0 and 1")),
    };
    skip_other_data_length(r, version)?;
    if r.read_bit()? {
        r.skip_bits(8)?; // crcCheckSum
    }
    Ok(StreamMuxConfig {
        version,
        audio,
        frame_length,
    })
}

/// The AudioSpecificConfig: inline in version 0, which carries no extensions after it; after
/// its length in bits, and padded to it, in version 1.
fn read_audio(r: &mut BitReader<'_>, version: u8) -> Result<AacConfig, Error> {
    if version == 0 {
        let (audio, after) = read_config(r, false)?;
        // Whether a core coder's delay follows wasn't observed, nor where a program
        // configuration of a form not observed ends.
        if after & 0b010 != 0 || audio.channels.is_none() && audio.channel_configuration == 0 {
            return Err(unsupported(
                "a LATM AudioSpecificConfig of a form not observed",
            ));
        }
        return Ok(audio);
    }
    let len = latm_value(r)?;
    let bytes = copy_bits(r, len)?;
    let mut inner = BitReader::new(&bytes);
    let (audio, _) = read_config(&mut inner, true)?;
    if inner.position() > len {
        return Err(invalid("a LATM AudioSpecificConfig longer than its length"));
    }
    Ok(audio)
}

/// Reads past the other data's length, if the config says other data follows the payloads:
/// ffmpeg doesn't step over the data by it.
fn skip_other_data_length(r: &mut BitReader<'_>, version: u8) -> Result<(), Error> {
    if !r.read_bit()? {
        return Ok(());
    }
    if version == 1 {
        latm_value(r)?;
        return Ok(());
    }
    // Bytes of the length, each after a bit saying whether another follows.
    while r.read_bit()? {
        r.skip_bits(8)?;
    }
    r.skip_bits(8)
}

/// A LATM value: 2 bits giving its bytes less one, then the bytes, first most significant.
fn latm_value(r: &mut BitReader<'_>) -> Result<u64, Error> {
    let bytes = r.read_bits(2)? + 1;
    r.read_bits(8 * bytes as u32)
}

/// The next `n` bits as bytes, the last one padded with zeros.
fn copy_bits(r: &mut BitReader<'_>, n: u64) -> Result<Vec<u8>, Error> {
    if n > r.bits_left() {
        return Err(Error::Truncated {
            at: r.position() / 8,
        });
    }
    let mut out = Vec::with_capacity(usize::try_from(n.div_ceil(8)).unwrap_or_default());
    let mut left = n;
    while left > 0 {
        let take = left.min(8) as u32;
        out.push((r.read_bits(take)? << (8 - take)) as u8);
        left -= u64::from(take);
    }
    Ok(out)
}

/// An AudioMuxElement's payload, and the config it was read with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Payload<'a> {
    /// The raw AAC frame, from its start to the element's end, as ffmpeg's decoder reads it.
    pub data: &'a [u8],
    /// The config in force.
    pub config: StreamMuxConfig,
}

/// Reads a LATM stream's AudioMuxElements one at a time, keeping the StreamMuxConfig in force:
/// the last one an element carried, or the one it was made with.
#[derive(Debug, Clone, Default)]
pub struct Demuxer {
    config: Option<StreamMuxConfig>,
    payload: Vec<u8>,
}

impl Demuxer {
    /// A demuxer with no config yet: the first element must carry one.
    pub fn new() -> Self {
        Self::default()
    }

    /// A demuxer whose elements use `config` until one carries another: a config given apart
    /// from the elements, or found further on, as ffmpeg decodes a stream's elements before
    /// its first config with that config.
    pub fn with_config(config: StreamMuxConfig) -> Self {
        Self {
            config: Some(config),
            payload: Vec::new(),
        }
    }

    /// The config in force.
    pub fn config(&self) -> Option<&StreamMuxConfig> {
        self.config.as_ref()
    }

    /// The payload of the last element read.
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// Puts `config` in force, as after an element whose config was taken for damage.
    pub fn set_config(&mut self, config: Option<StreamMuxConfig>) {
        self.config = config;
    }

    /// Reads one AudioMuxElement, whose config is in it (`in_band`, as in LOAS) or given apart,
    /// and gives its payload. An element whose payload length runs past its end, or ends
    /// more than 256 bits before it, is refused, as ffmpeg refuses it. A config that doesn't
    /// read leaves the one in force.
    /// Fields running past the element's end make it invalid, not cut short: its LOAS frame,
    /// or its container's packet, says where it ends.
    pub fn element(&mut self, element: &[u8], in_band: bool) -> Result<Payload<'_>, Error> {
        match self.read(element, in_band) {
            Err(Error::Truncated { .. }) => Err(invalid("a LATM element shorter than its fields")),
            Err(e) => Err(e),
            Ok(config) => Ok(Payload {
                data: &self.payload,
                config,
            }),
        }
    }

    fn read(&mut self, element: &[u8], in_band: bool) -> Result<StreamMuxConfig, Error> {
        let mut r = BitReader::new(element);
        if in_band && !r.read_bit()? {
            self.config = Some(read_stream_mux_config(&mut r)?);
        }
        let config = self
            .config
            .ok_or(invalid("a LATM element before any StreamMuxConfig"))?;
        let declared = payload_length(&mut r, &config)?;
        let rest = r.bits_left();
        if declared.saturating_mul(8) > rest {
            return Err(invalid("a LATM payload longer than its element"));
        }
        if rest - declared * 8 > MAX_AFTER_PAYLOAD {
            return Err(invalid(
                "a LATM element with more than 256 bits after its payload",
            ));
        }
        copy_rest(element, r.position(), &mut self.payload);
        Ok(config)
    }
}

/// A payload's length in bytes: frame length type 1's fixed one, or the bytes before it
/// (each 255 adds another).
fn payload_length(r: &mut BitReader<'_>, config: &StreamMuxConfig) -> Result<u64, Error> {
    if let Some(bytes) = config.frame_length {
        return Ok(u64::from(bytes));
    }
    let mut bytes = 0u64;
    loop {
        let part = r.read_bits(8)?;
        bytes += part;
        if part != 255 {
            return Ok(bytes);
        }
    }
}

/// Copies `data` from bit `at` to its end into `out`, shifted to start a byte.
fn copy_rest(data: &[u8], at: u64, out: &mut Vec<u8>) {
    let shift = (at % 8) as u32;
    let from = usize::try_from(at / 8).ok().and_then(|i| data.get(i..));
    let from = from.unwrap_or_default();
    out.clear();
    if shift == 0 {
        out.extend_from_slice(from);
        return;
    }
    let next = from.iter().skip(1).chain([&0]);
    out.extend(
        from.iter()
            .zip(next)
            .map(|(a, b)| (a << shift) | (b >> (8 - shift))),
    );
    // The last byte holds only the zeros shifted in when the bits left fit in one less.
    let bits = 8 * from.len() as u64 - u64::from(shift);
    out.truncate(usize::try_from(bits.div_ceil(8)).unwrap_or_default());
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

#[cfg(test)]
mod tests;
