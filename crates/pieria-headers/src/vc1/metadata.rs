//! The Simple and Main profiles' sequence metadata, which a container carries in place of a
//! sequence header (SMPTE ST 421:2013, annex J): `STRUCT_C`, the four bytes Matroska and ASF
//! put after a `BITMAPINFOHEADER`, and annex L's serialized sequence layer, which adds the
//! picture size (`STRUCT_A`) and the level, HRD and frame rate (`STRUCT_B`).

use pieria_bits::BitReader;
use pieria_core::Error;

use super::Profile;
use crate::invalid;

/// `STRUCT_C` (annex J.2, tables 263 and 264).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructC {
    /// The Simple or Main profile's coding tools.
    SimpleMain(SimpleMain),
    /// The Advanced profile, whose `STRUCT_C` holds only the profile: its sequence header
    /// travels in the stream.
    Advanced,
}

impl StructC {
    /// The profile it names.
    pub fn profile(&self) -> Profile {
        match self {
            Self::SimpleMain(s) => s.profile,
            Self::Advanced => Profile::Advanced,
        }
    }
}

/// The Simple and Main profiles' `STRUCT_C` fields (annex J.1, table 263).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimpleMain {
    /// Simple or Main.
    pub profile: Profile,
    /// `FRMRTQ_POSTPROC` and `BITRTQ_POSTPROC`, the post-processing indicators of table 258.
    pub postproc: (u8, u8),
    /// `LOOPFILTER`.
    pub loop_filter: bool,
    /// `MULTIRES`: whether frames may be coded at a smaller size.
    pub multires: bool,
    /// `FASTUVMC`.
    pub fast_uv_mc: bool,
    /// `EXTENDED_MV`.
    pub extended_mv: bool,
    /// `DQUANT`, 0 to 2; 3 is reserved, kept as written.
    pub dquant: u8,
    /// `VSTRANSFORM`.
    pub vstransform: bool,
    /// `OVERLAP`.
    pub overlap: bool,
    /// `SYNCMARKER`.
    pub sync_marker: bool,
    /// `RANGERED`: whether each frame says if it's range reduced.
    pub range_reduction: bool,
    /// `MAXBFRAMES`: the most B-frames in a row; 0 means none, and frames come in display
    /// order (clause 5.4).
    pub max_b_frames: u8,
    /// `QUANTIZER` (table 259).
    pub quantizer: u8,
    /// `FINTERPFLAG`.
    pub frame_interpolation: bool,
    /// `Reserved6`, which annex J.2 has be 1. Streams made before the standard have 0 here
    /// and differ in their block layer (`docs/observations/vc1-early-streams.md`).
    pub reserved6: bool,
}

/// Annex L's sequence layer (table 265): the 36 bytes before the frames of a serialized
/// stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SequenceLayer {
    /// `NUMFRAMES`, None for 0xFFFFFF: an endless or longer stream.
    pub frames: Option<u32>,
    /// `STRUCT_C`.
    pub struct_c: StructC,
    /// `HORIZ_SIZE`, the coded width (annex J.1.3); 0 is allowed for the Advanced profile.
    pub width: u32,
    /// `VERT_SIZE`, the coded height (annex J.1.4).
    pub height: u32,
    /// `LEVEL` (annex J.1.2): Simple 0 low, 2 medium; Main 0, 2 or 4 high; Advanced 0 to 4.
    pub level: u8,
    /// `CBR`: whether the stream was coded at a constant bit rate.
    pub cbr: bool,
    /// `HRD_BUFFER` in milliseconds and `HRD_RATE` in bits per second, for Simple and Main.
    pub hrd: Option<(u32, u32)>,
    /// `FRAMERATE`, the rounded frames per second, None where it's 0xFFFFFFFF (unknown).
    pub frame_rate: Option<u32>,
}

/// The four-bit profile codes of annex J.1.1.
const SIMPLE: u8 = 0;
const MAIN: u8 = 4;
const ADVANCED: u8 = 12;

/// Reads `STRUCT_C` from the first four bytes of `data`, most significant byte first (annex L).
/// Refused for a profile code annex J.1.1 reserves. Its reserved bits aren't checked: nothing
/// read here depends on them.
pub fn parse_struct_c(data: &[u8]) -> Result<StructC, Error> {
    let word = data.get(..4).ok_or(Error::Truncated {
        at: u64::try_from(data.len()).unwrap_or(u64::MAX),
    })?;
    let mut r = BitReader::new(word);
    let mut take = |n| u8::try_from(r.read_bits(n)?).map_err(|_| invalid("a field too wide"));
    let profile = match take(4)? {
        SIMPLE => Profile::Simple,
        MAIN => Profile::Main,
        ADVANCED => return Ok(StructC::Advanced),
        _ => return Err(invalid("a VC-1 profile the standard reserves")),
    };
    let postproc = (take(3)?, take(5)?);
    let loop_filter = take(1)? == 1;
    take(1)?; // Reserved3
    let multires = take(1)? == 1;
    take(1)?; // Reserved4
    let fast_uv_mc = take(1)? == 1;
    let extended_mv = take(1)? == 1;
    let dquant = take(2)?;
    let vstransform = take(1)? == 1;
    take(1)?; // Reserved5
    let overlap = take(1)? == 1;
    let sync_marker = take(1)? == 1;
    let range_reduction = take(1)? == 1;
    let max_b_frames = take(3)?;
    let quantizer = take(2)?;
    let frame_interpolation = take(1)? == 1;
    let reserved6 = take(1)? == 1;
    Ok(StructC::SimpleMain(SimpleMain {
        profile,
        postproc,
        loop_filter,
        multires,
        fast_uv_mc,
        extended_mv,
        dquant,
        vstransform,
        overlap,
        sync_marker,
        range_reduction,
        max_b_frames,
        quantizer,
        frame_interpolation,
        reserved6,
    }))
}

/// The largest picture side annex J.1.3 and J.1.4 allow.
const MAX_SIZE: u32 = 8192;

/// Reads annex L's sequence layer from the start of `data`: nine 32-bit words, each
/// little-endian but `STRUCT_C`. Refused unless its fixed words (the `0xC5` byte, 4 and 12)
/// are there, or if a side is outside 2 to 8192 (0 allowed for the Advanced profile).
pub fn parse_sequence_layer(data: &[u8]) -> Result<SequenceLayer, Error> {
    let words: &[u8; 36] = data.first_chunk().ok_or(Error::Truncated {
        at: u64::try_from(data.len()).unwrap_or(u64::MAX),
    })?;
    let word = |i: usize| {
        let at = i * 4;
        words
            .get(at..at + 4)
            .and_then(|w| <[u8; 4]>::try_from(w).ok())
            .map_or(0, u32::from_le_bytes)
    };
    if word(0) >> 24 != 0xC5 || word(1) != 4 || word(5) != 12 {
        return Err(invalid("a VC-1 sequence layer without its fixed words"));
    }
    let struct_c = parse_struct_c(words.get(8..12).unwrap_or_default())?;
    let (height, width) = (word(3), word(4));
    let simple_main = matches!(struct_c, StructC::SimpleMain(_));
    // Annex J.2 lets the Advanced profile leave STRUCT_A as zeros.
    let allowed = |side: u32| (2..=MAX_SIZE).contains(&side) || !simple_main && side == 0;
    if !allowed(width) || !allowed(height) {
        return Err(invalid("a VC-1 picture size outside 2 to 8192"));
    }
    let frames = word(0) & 0x00FF_FFFF;
    let b = word(6);
    Ok(SequenceLayer {
        frames: (frames != 0x00FF_FFFF).then_some(frames),
        struct_c,
        width,
        height,
        level: u8::try_from(b >> 29).unwrap_or(0),
        cbr: (b >> 28) & 1 == 1,
        hrd: simple_main.then_some((b & 0x00FF_FFFF, word(7))),
        frame_rate: Some(word(8)).filter(|&r| r != u32::MAX),
    })
}
