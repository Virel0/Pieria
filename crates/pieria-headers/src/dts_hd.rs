//! DTS-HD's extension substream header and its audio asset descriptors (ETSI TS 102 114 v1.6.1,
//! 7.5.2 and 7.5.3, tables 7-2 and 7-5 to 7-7), read as far as each asset's coding components:
//! what tells lossless DTS-HD Master Audio from High Resolution and Express.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::dts::{byte, small, speaker_count};
use crate::invalid;

/// The sync word an extension substream starts with.
pub const SUBSTREAM_SYNC: u32 = 0x6458_2025;

/// Coding components in `nuCoreExtensionMask`'s bits (table 7-15).
pub mod components {
    /// The core in the core substream.
    pub const CORE: u16 = 0x001;
    /// XXCH with the core substream's core.
    pub const BC_XXCH: u16 = 0x002;
    /// X96 with the core substream's core.
    pub const BC_X96: u16 = 0x004;
    /// XCH with the core substream's core.
    pub const BC_XCH: u16 = 0x008;
    /// A core in the extension substream.
    pub const EXSS_CORE: u16 = 0x010;
    /// The extended bit rate extension.
    pub const XBR: u16 = 0x020;
    /// Channels beyond 5.1.
    pub const XXCH: u16 = 0x040;
    /// The 96 kHz frequency extension.
    pub const X96: u16 = 0x080;
    /// Low bit rate coding.
    pub const LBR: u16 = 0x100;
    /// The lossless extension.
    pub const XLL: u16 = 0x200;
}

/// Sample rates by `nuMaxSampleRate` (table 7-9).
const ASSET_RATES: [u32; 16] = [
    8_000, 16_000, 32_000, 64_000, 128_000, 22_050, 44_100, 88_200, 176_400, 352_800, 12_000,
    24_000, 48_000, 96_000, 192_000, 384_000,
];

/// The first 11 bits of the reserved area of every DTS:X asset descriptor observed.
pub const DTS_X_START: u64 = 0b000_1100_0000;

/// What an extension substream's header says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DtsHdSubstream {
    /// Which of up to four extension substreams this is.
    pub index: u8,
    /// The header's size in bytes.
    pub header_size: usize,
    /// The substream's size in bytes, header included.
    pub size: usize,
    /// Whether the header carries the fields that stay the same for the whole stream; the
    /// assets' format fields are only known when it does.
    pub static_fields: bool,
    /// Samples per channel per frame, at the reference clock, if the static fields give it.
    pub frame_duration: Option<u32>,
    /// The audio assets.
    pub assets: Vec<DtsHdAsset>,
}

/// One audio asset of an extension substream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtsHdAsset {
    /// Its index.
    pub index: u8,
    /// Bits per sample, the most of any channel.
    pub bit_depth: Option<u8>,
    /// The highest sample rate of any channel.
    pub sample_rate: Option<u32>,
    /// How many channels can be decoded.
    pub channels: Option<u16>,
    /// Which speakers the channels feed, as a [`speaker`](crate::dts::speaker) mask, if given.
    pub speakers: Option<u16>,
    /// For channels that aren't speaker feeds: 2 Lt/Rt, 3 headphones (table 7-11).
    pub representation_type: Option<u8>,
    /// 0 several components, 1 lossless alone, 2 low bit rate alone, 3 auxiliary (table 7-14).
    pub coding_mode: u8,
    /// The coding components, as a [`components`] mask.
    pub components: u16,
    /// Whether a lossless asset carries DTS:X: learned by observation, as no free
    /// specification says (`docs/observations/dts-x.md`). `None` for other assets, and where the
    /// descriptor holds something not observed.
    pub dts_x: Option<bool>,
    /// The asset's bytes in the substream (`nuAssetFsize`); its data follow the header, after
    /// the assets before it.
    pub size: usize,
    /// Whether each channel feeds one speaker (`bOne2OneMapChannels2Speakers`), if the static
    /// fields say.
    pub one_to_one: Option<bool>,
    /// Where the asset's lossless (XLL) data are, if it has any.
    pub xll: Option<XllPlace>,
    /// Where the asset's XBR data are in the substream, if it has some.
    pub xbr: Option<ComponentPlace>,
    /// Where the asset's XXCH data are in the substream, if it has some.
    pub xxch: Option<ComponentPlace>,
    /// Where the asset's X96 data are in the substream, if it has some.
    pub x96: Option<ComponentPlace>,
}

/// Where a coding component's data sit among an asset's data (table 7-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComponentPlace {
    /// Bytes from the start of the asset's data, past the components before it.
    pub offset: usize,
    /// Its bytes (`nuExSSXBRFsize`, `nuExSSXXCHFsize`, `nuExSSX96Fsize`).
    pub size: usize,
}

/// Where an asset's lossless (XLL) data sit among its data, and how they're scheduled (table
/// 7-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XllPlace {
    /// Bytes from the start of the asset's data, past the components before it.
    pub offset: usize,
    /// Its bytes (`nuExSSXLLFsize`).
    pub size: usize,
    /// Where the asset says an XLL frame starts in this substream: the bytes from the start of
    /// the XLL data to its sync word (`nuExSSXLLSyncOffset`) and the frames to wait before
    /// decoding it after synchronizing (`nuInitLLDecDlyFrames`). `None` where the asset has no
    /// sync word here (`bExSSXLLSyncPresent` clear).
    pub sync: Option<(usize, u32)>,
}

/// What the substream header says that its asset descriptors depend on.
struct Context {
    static_fields: bool,
    /// The speaker count of each mixing output configuration, if mixing metadata is enabled.
    mix_outputs: Vec<u32>,
    /// The width of the substream's size fields: 16 or 20 bits.
    size_bits: u32,
    /// The frame duration in reference clock periods, if the static fields give it.
    frame_duration: Option<u32>,
}

/// Reads an extension substream's header and its assets' descriptors (table 7-2).
pub fn parse_substream(data: &[u8]) -> Result<DtsHdSubstream, Error> {
    let mut r = BitReader::new(data);
    if r.read_bits(32)? != u64::from(SUBSTREAM_SYNC) {
        return Err(invalid("a DTS-HD substream without its sync word"));
    }
    r.skip_bits(8)?; // UserDefinedBits
    let index = byte(&mut r, 2)?;
    let (header_bits, size_bits) = if r.read_bit()? { (12, 20) } else { (8, 16) };
    let header_size = small(&mut r, header_bits)? + 1;
    let size = small(&mut r, size_bits)? + 1;
    let mut ctx = Context {
        static_fields: r.read_bit()?,
        mix_outputs: Vec::new(),
        size_bits,
        frame_duration: None,
    };
    let (mut frame_duration, mut asset_count) = (None, 1);
    if ctx.static_fields {
        r.skip_bits(2)?; // nuRefClockCode
        frame_duration = Some(512 * (small(&mut r, 3)? + 1));
        ctx.frame_duration = frame_duration;
        if r.read_bit()? {
            r.skip_bits(36)?; // time stamp
        }
        let presentations = small(&mut r, 3)? + 1;
        asset_count = small(&mut r, 3)? + 1;
        let mut active = Vec::new();
        for _ in 0..presentations {
            active.push(r.read_bits(u32::from(index) + 1)?);
        }
        for mask in active {
            for ss in 0..=index {
                if (mask >> ss) & 1 == 1 {
                    r.skip_bits(8)?; // nuActiveAssetMask
                }
            }
        }
        if r.read_bit()? {
            r.skip_bits(2)?; // nuMixMetadataAdjLevel
            let mask_bits = (small(&mut r, 2)? + 1) << 2;
            for _ in 0..=small(&mut r, 2)? {
                let mask = u16::try_from(r.read_bits(mask_bits)?).unwrap_or(0);
                ctx.mix_outputs.push(speaker_count(mask));
            }
        }
    }
    let mut sizes = Vec::new();
    for _ in 0..asset_count {
        sizes.push(small(&mut r, size_bits)? + 1); // nuAssetFsize
    }
    let mut assets = Vec::new();
    for size in sizes {
        let mut a = asset(&mut r, &ctx)?;
        a.size = usize::try_from(size).unwrap_or(usize::MAX);
        assets.push(a);
    }
    Ok(DtsHdSubstream {
        index,
        header_size: usize::try_from(header_size).unwrap_or(usize::MAX),
        size: usize::try_from(size).unwrap_or(usize::MAX),
        static_fields: ctx.static_fields,
        frame_duration,
        assets,
    })
}

/// What an asset's static metadata says, and what its dynamic metadata depends on.
#[derive(Default)]
struct Static {
    bit_depth: Option<u8>,
    sample_rate: Option<u32>,
    channels: Option<u16>,
    speakers: Option<u16>,
    representation_type: Option<u8>,
    one_to_one: bool,
    stereo_downmix: bool,
    six_channel_downmix: bool,
}

/// Reads an audio asset descriptor as far as its coding components, then steps to its end.
fn asset(r: &mut BitReader<'_>, ctx: &Context) -> Result<DtsHdAsset, Error> {
    let start = r.position();
    let size = u64::from(small(r, 9)? + 1);
    let index = byte(r, 3)?;
    let s = if ctx.static_fields {
        static_metadata(r)?
    } else {
        Static::default()
    };
    let mixing = dynamic_metadata(r, ctx, &s)?;
    let coding_mode = byte(r, 2)?;
    let (components, places) = navigation(r, coding_mode, ctx.size_bits)?;
    let end = start.saturating_add(size * 8);
    let dts_x = if decoder_settings(r, end, ctx, &s, mixing, components)? {
        dts_x(r, end, components)?
    } else {
        None
    };
    let to_end = end
        .checked_sub(r.position())
        .ok_or(invalid("a DTS-HD asset descriptor longer than its size"))?;
    r.skip_bits(to_end)?;
    Ok(DtsHdAsset {
        index,
        bit_depth: s.bit_depth,
        sample_rate: s.sample_rate,
        channels: s.channels,
        speakers: s.speakers,
        representation_type: s.representation_type,
        coding_mode,
        components,
        dts_x,
        size: 0,
        one_to_one: ctx.static_fields.then_some(s.one_to_one),
        xll: places.xll,
        xbr: places.xbr,
        xxch: places.xxch,
        x96: places.x96,
    })
}

/// Where an asset's XLL, XBR, XXCH and X96 data are among its data.
#[derive(Default)]
struct Places {
    xll: Option<XllPlace>,
    xbr: Option<ComponentPlace>,
    xxch: Option<ComponentPlace>,
    x96: Option<ComponentPlace>,
}

/// Reads the coding components and their navigation fields (table 7-7, by `nuCodingMode`),
/// and where the lossless, XBR, XXCH and X96 data are among the asset's data: after the components
/// before them, in the order the table gives their sizes.
fn navigation(
    r: &mut BitReader<'_>,
    coding_mode: u8,
    size_bits: u32,
) -> Result<(u16, Places), Error> {
    let components = match coding_mode {
        0 => u16::try_from(r.read_bits(12)?).unwrap_or(0),
        1 => components::XLL,
        2 => components::LBR,
        _ => 0,
    };
    let has = |c: u16| components & c != 0;
    let mut before: u64 = 0;
    if coding_mode == 0 && has(components::EXSS_CORE) {
        before += r.read_bits(14)? + 1; // nuExSSCoreFsize
        skip_if(r, 2)?; // nuExSSCoreSyncDistInFrames
    }
    let mut places = Places::default();
    for (component, bits) in [
        (components::XBR, 14),
        (components::XXCH, 14),
        (components::X96, 12),
    ] {
        if coding_mode == 0 && has(component) {
            let size = r.read_bits(bits)? + 1;
            let place = Some(ComponentPlace {
                offset: usize::try_from(before).unwrap_or(usize::MAX),
                size: usize::try_from(size).unwrap_or(usize::MAX),
            });
            match component {
                components::XBR => places.xbr = place,
                components::XXCH => places.xxch = place,
                components::X96 => places.x96 = place,
                _ => {}
            }
            before += size;
        }
    }
    if has(components::LBR) {
        before += r.read_bits(14)? + 1; // nuExSSLBRFsize
        skip_if(r, 2)?;
    }
    if has(components::XLL) {
        let size = r.read_bits(size_bits)? + 1; // nuExSSXLLFsize
        let mut sync = None;
        if r.read_bit()? {
            r.skip_bits(4)?; // nuPeakBRCntrlBuffSzkB
            let delay_bits = small(r, 5)? + 1;
            let delay = small(r, delay_bits)?;
            let offset = r.read_bits(size_bits)?;
            sync = Some((usize::try_from(offset).unwrap_or(usize::MAX), delay));
        }
        places.xll = Some(XllPlace {
            offset: usize::try_from(before).unwrap_or(usize::MAX),
            size: usize::try_from(size).unwrap_or(usize::MAX),
            sync,
        });
    }
    if coding_mode == 0 {
        r.skip_bits(16 * u64::from((components >> 10).count_ones()))?; // RESERVED_1, RESERVED_2
    }
    if coding_mode == 3 {
        r.skip_bits(14 + 8)?; // nuExSSAuxFsize, nuAuxCodecID
        skip_if(r, 3)?;
    }
    Ok((components, places))
}

/// Steps over the fields after the navigation data (table 7-7): the DTS-HD stream ID,
/// one-to-one mixing, the secondary decoder flag and Rev2 DRC. A descriptor may end before the
/// later of them: in files observed, older descriptors ended right after the secondary decoder
/// flag, and the specification has decoders find the end from the descriptor's size. Says
/// false if Rev2 DRC is there in a form whose length isn't known.
fn decoder_settings(
    r: &mut BitReader<'_>,
    end: u64,
    ctx: &Context,
    s: &Static,
    mixing: bool,
    components: u16,
) -> Result<bool, Error> {
    if components & components::XLL != 0 {
        r.skip_bits(3)?; // nuDTSHDStreamID
    }
    let more = |r: &BitReader<'_>| r.position() < end;
    if s.one_to_one && !ctx.mix_outputs.is_empty() && !mixing && more(r) && r.read_bit()? {
        let per_channel = r.read_bit()?;
        for &outputs in &ctx.mix_outputs {
            r.skip_bits(6 * if per_channel { u64::from(outputs) } else { 1 })?;
        }
    }
    if more(r) {
        r.skip_bits(1)?; // bDecodeAssetInSecondaryDecoder
    }
    if more(r) && r.read_bit()? {
        // DRCversion_Rev2, then for version 1, as table 7-7's syntax assumes, one value per 256
        // periods of the frame. Other versions leave the rest of the layout unknown.
        if r.read_bits(4)? != 1 {
            return Ok(false);
        }
        let Some(duration) = ctx.frame_duration else {
            return Ok(false);
        };
        r.skip_bits(8 * u64::from(duration / 256))?;
    }
    Ok(true)
}

/// Whether a lossless asset carries DTS:X, from its descriptor's reserved area, between `r` and
/// `end`. In the files observed (`docs/observations/dts-x.md`), DTS:X assets held at least 64
/// bits there starting with the 11 bits [`DTS_X_START`]; the others held only the zero bits
/// that pad a descriptor to a whole byte. Anything else is `None`.
fn dts_x(r: &mut BitReader<'_>, end: u64, components: u16) -> Result<Option<bool>, Error> {
    if components & components::XLL == 0 {
        return Ok(None);
    }
    let Some(reserved) = end.checked_sub(r.position()) else {
        return Ok(None);
    };
    Ok(if reserved < 8 {
        let bits = u32::try_from(reserved).unwrap_or(0);
        (r.peek_bits(bits)? == 0).then_some(false)
    } else if reserved >= 64 && r.peek_bits(11)? == DTS_X_START {
        Some(true)
    } else {
        None
    })
}

/// Reads a flag and, if it's set, steps over the `n` bits it announces.
fn skip_if(r: &mut BitReader<'_>, n: u64) -> Result<(), Error> {
    if r.read_bit()? {
        r.skip_bits(n)?;
    }
    Ok(())
}

/// Reads an asset's static metadata (table 7-5).
fn static_metadata(r: &mut BitReader<'_>) -> Result<Static, Error> {
    if r.read_bit()? {
        r.skip_bits(4)?; // nuAssetTypeDescriptor
    }
    if r.read_bit()? {
        r.skip_bits(24)?; // LanguageDescriptor
    }
    if r.read_bit()? {
        let bytes = r.read_bits(10)? + 1;
        r.skip_bits(bytes * 8)?; // InfoTextString
    }
    let mut s = Static {
        bit_depth: Some(byte(r, 5)? + 1),
        sample_rate: ASSET_RATES.get(usize::from(byte(r, 4)?)).copied(),
        ..Static::default()
    };
    let channels = u16::from(byte(r, 8)?) + 1;
    s.channels = Some(channels);
    if !r.read_bit()? {
        s.representation_type = Some(byte(r, 3)?);
        return Ok(s);
    }
    s.one_to_one = true;
    s.stereo_downmix = channels > 2 && r.read_bit()?;
    s.six_channel_downmix = channels > 6 && r.read_bit()?;
    let mask_bits = if r.read_bit()? {
        let bits = (small(r, 2)? + 1) << 2;
        s.speakers = Some(u16::try_from(r.read_bits(bits)?).unwrap_or(0));
        Some(bits)
    } else {
        None
    };
    let sets = small(r, 3)?;
    if sets > 0 {
        let bits = mask_bits.ok_or(invalid("DTS-HD speaker remapping without a mask size"))?;
        let mut layouts = Vec::new();
        for _ in 0..sets {
            layouts.push(u16::try_from(r.read_bits(bits)?).unwrap_or(0));
        }
        for layout in layouts {
            let decoded = small(r, 5)? + 1;
            for _ in 0..speaker_count(layout) {
                let coefficients = r.read_bits(decoded)?.count_ones();
                r.skip_bits(5 * u64::from(coefficients))?; // nuSpkrRemapCodes
            }
        }
    }
    Ok(s)
}

/// Steps over an asset's dynamic metadata (table 7-6), saying whether it held mixing metadata.
fn dynamic_metadata(r: &mut BitReader<'_>, ctx: &Context, s: &Static) -> Result<bool, Error> {
    let drc = r.read_bit()?;
    if drc {
        r.skip_bits(8)?; // nuDRCCode
    }
    if r.read_bit()? {
        r.skip_bits(5)?; // nuDialNormCode
    }
    if drc && s.stereo_downmix {
        r.skip_bits(8)?; // nuDRC2ChDmixCode
    }
    if ctx.mix_outputs.is_empty() || !r.read_bit()? {
        return Ok(false);
    }
    r.skip_bits(1 + 6)?; // bExternalMixFlag, nuPostMixGainAdjCode
    let control = r.read_bits(2)?;
    r.skip_bits(if control < 3 { 3 } else { 8 })?;
    let per_channel = r.read_bit()?;
    for &outputs in &ctx.mix_outputs {
        r.skip_bits(6 * if per_channel { u64::from(outputs) } else { 1 })?;
    }
    let mut decoded = vec![u32::from(s.channels.unwrap_or(0))];
    if s.six_channel_downmix {
        decoded.push(6);
    }
    if s.stereo_downmix {
        decoded.push(2);
    }
    for &outputs in &ctx.mix_outputs {
        for &channels in &decoded {
            for _ in 0..channels {
                let coefficients = r.read_bits(outputs)?.count_ones();
                r.skip_bits(6 * u64::from(coefficients))?; // nuMixCoeffs
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
