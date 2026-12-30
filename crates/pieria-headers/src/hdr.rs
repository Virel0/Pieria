//! What a video stream says of its HDR light: SMPTE ST 2086's mastering display and CTA-861.3's
//! content light level, as H.264's and H.265's SEI messages carry them (payload types 137 and
//! 144; H.265 annex D.2.28 and D.2.35, H.264 annex D.1.29 and D.1.31) and AV1's metadata OBUs
//! (`METADATA_TYPE_HDR_MDCV` and `METADATA_TYPE_HDR_CLL`, 5.8.4 and 5.8.5). Luminances are
//! given here in H.265's units, 0.0001 cd/m2, and chromaticities in its steps of 0.00002,
//! whichever stream they came from. MP4's boxes for them, `mdcv` and `clli` or `SmDm` and
//! `CoLL`, are read too, as observed (`docs/observations/vp9-in-mp4.md`). Also whether HDR10+ dynamic metadata (SMPTE ST 2094-40)
//! comes with them, as an ITU-T T.35 message: SEI payload type 4 (H.264 D.1.6, H.265 D.2.6) or
//! AV1's `METADATA_TYPE_ITUT_T35` (5.8.2), told by its first bytes as observed
//! (`docs/observations/hdr10-plus.md`); its own syntax, in a paid standard, isn't read.

use crate::nal::rbsp;

/// The SEI payload types of a mastering display colour volume and a content light level.
const MASTERING_DISPLAY: u64 = 137;
const CONTENT_LIGHT: u64 = 144;
/// AV1's metadata OBU type and its two HDR metadata types.
const OBU_METADATA: u8 = 5;
const HDR_CLL: u64 = 1;
const HDR_MDCV: u64 = 2;
/// The SEI payload type, and AV1's metadata type, of a message registered by ITU-T T.35.
const USER_DATA_REGISTERED: u64 = 4;
const ITUT_T35: u64 = 4;
/// The first bytes of an ITU-T T.35 message that ffprobe takes as HDR10+: country code 0xB5
/// (United States, T.35 annex A), terminal provider code 0x003C, terminal provider oriented code
/// 0x0001 and application identifier 4; any application version follows.
const HDR10_PLUS: [u8; 6] = [0xB5, 0x00, 0x3C, 0x00, 0x01, 0x04];

/// A mastering display, as ST 2086 describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mastering {
    /// The x and y chromaticities of its three primaries, in steps of 0.00002 (G, B, R in
    /// SEI messages; R, G, B in AV1's and `SmDm` boxes, whose 0.16 fixed point is turned into
    /// these steps).
    pub primaries: [[u16; 2]; 3],
    /// The x and y chromaticities of its white, in steps of 0.00002 likewise.
    pub white: [u16; 2],
    /// Its peak luminance, in 0.0001 cd/m2.
    pub max_luminance: u64,
    /// Its black, its minimum luminance, in 0.0001 cd/m2.
    pub min_luminance: u64,
}

/// A content light level, as CTA-861.3 describes it, in cd/m2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentLight {
    /// `MaxCLL`: the brightest pixel; 0 where unknown.
    pub max_cll: u16,
    /// `MaxFALL`: the brightest frame's average; 0 where unknown.
    pub max_fall: u16,
}

/// What one SEI NAL unit or metadata OBU said, where it said anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HdrLight {
    /// The mastering display, if given.
    pub mastering: Option<Mastering>,
    /// The content light level, if given.
    pub content: Option<ContentLight>,
    /// Whether HDR10+ dynamic metadata came with them.
    pub hdr10_plus: bool,
}

/// Whether an ITU-T T.35 message, from its country code on, is HDR10+ dynamic metadata, as
/// ffprobe tells it: by its country, terminal provider, provider oriented code and application
/// identifier, whatever its application version.
pub fn is_hdr10_plus(t35: &[u8]) -> bool {
    t35.len() > HDR10_PLUS.len() && t35.starts_with(&HDR10_PLUS)
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes([*bytes.first()?, *bytes.get(1)?]))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let high = u16_at(data, at)?;
    let low = u16_at(data, at.checked_add(2)?)?;
    Some(u32::from(high) << 16 | u32::from(low))
}

/// Primaries, white and the two luminances as both syntaxes lay them out: 16 bits each for six
/// primary values and two white values, then two 32-bit luminances.
fn mastering(data: &[u8], scale: impl Fn(u32, u32) -> (u64, u64)) -> Option<Mastering> {
    let value = |i: usize| u16_at(data, i * 2);
    let pair = |i: usize| Some([value(i)?, value(i + 1)?]);
    let (max_luminance, min_luminance) = scale(u32_at(data, 16)?, u32_at(data, 20)?);
    Some(Mastering {
        primaries: [pair(0)?, pair(2)?, pair(4)?],
        white: pair(6)?,
        max_luminance,
        min_luminance,
    })
}

fn content_light(data: &[u8]) -> Option<ContentLight> {
    Some(ContentLight {
        max_cll: u16_at(data, 0)?,
        max_fall: u16_at(data, 2)?,
    })
}

/// The HDR light the SEI messages of an SEI NAL unit's payload (after its header, with its
/// emulation prevention bytes) give: each message's type and size are runs of 255 then a last
/// byte, summed (H.264 clause 7.3.2.3.1, H.265 clause 7.3.5). A message cut short, or one of
/// the two too short for its syntax, is left out; messages after a cut one are not read.
pub fn sei_light(payload: &[u8]) -> HdrLight {
    let data = rbsp(payload);
    let mut light = HdrLight::default();
    for (kind, message) in sei_messages(&data) {
        match kind {
            MASTERING_DISPLAY => {
                if let Some(m) = mastering(message, |max, min| (max.into(), min.into())) {
                    light.mastering = Some(m);
                }
            }
            CONTENT_LIGHT => light.content = content_light(message).or(light.content),
            USER_DATA_REGISTERED => light.hdr10_plus |= is_hdr10_plus(message),
            _ => {}
        }
    }
    light
}

/// The SEI messages in `data`, an SEI NAL unit's payload without its emulation prevention bytes:
/// each one's type and bytes, up to its end or the first message cut short.
pub(crate) fn sei_messages(data: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    let mut rest = data;
    std::iter::from_fn(move || {
        if rest == [0x80] {
            return None; // the RBSP's trailing bits
        }
        let (kind, after) = sei_number(rest)?;
        let (size, after) = sei_number(after)?;
        let (message, after) = after.split_at_checked(usize::try_from(size).ok()?)?;
        rest = after;
        Some((kind, message))
    })
}

/// An SEI message's type or size: bytes of 255, each adding 255, then a last byte added. At
/// most a few thousand bytes of 255 can come before the NAL unit ends, so the sum stays small.
fn sei_number(data: &[u8]) -> Option<(u64, &[u8])> {
    let mut value = 0u64;
    for (i, &byte) in data.iter().enumerate() {
        value = value.saturating_add(u64::from(byte));
        if byte != 0xFF {
            return Some((value, data.get(i + 1..)?));
        }
    }
    None
}

/// An AV1 chromaticity, in 0.16 fixed point (1/65,536), in SEI messages' steps of 0.00002
/// (1/50,000), to the nearest.
fn chromaticity_steps(value: u16) -> u16 {
    u16::try_from((u32::from(value) * 50_000 + 32_768) / 65_536).unwrap_or(u16::MAX)
}

/// A mastering display in AV1's units.
fn fixed_point_mastering(data: &[u8]) -> Option<Mastering> {
    let m = mastering(data, |max, min| {
        (
            u64::from(max) * 10_000 / 256,
            u64::from(min) * 10_000 / 16_384,
        )
    })?;
    Some(Mastering {
        primaries: m.primaries.map(|xy| xy.map(chromaticity_steps)),
        white: m.white.map(chromaticity_steps),
        ..m
    })
}

/// The HDR light an AV1 OBU gives, if it is a metadata OBU of an HDR type: `payload` is what
/// follows its header and size. AV1 codes the mastering display's peak in 1/256 cd/m2 and its
/// black in 1/16384, both turned into 0.0001 cd/m2, rounding down, and its chromaticities in
/// 0.16 fixed point, turned into steps of 0.00002, to the nearest.
pub fn av1_light(obu_type: u8, payload: &[u8]) -> HdrLight {
    let mut light = HdrLight::default();
    if obu_type != OBU_METADATA {
        return light;
    }
    let Some((kind, data)) = crate::av1::metadata_type(payload) else {
        return light;
    };
    match kind {
        HDR_CLL => light.content = content_light(data),
        HDR_MDCV => light.mastering = fixed_point_mastering(data),
        ITUT_T35 => light.hdr10_plus = is_hdr10_plus(data),
        _ => {}
    }
    light
}

/// The metadata OBUs that say `light` in AV1 (5.8.3 and 5.8.4), each with its header and size, as
/// they go between a key frame's sequence header and its frame: what [`av1_light`] reads back, to
/// the nearest step of AV1's units. The primaries are red, green and blue, as AV1 has them. A
/// luminance past AV1's 32 bits is its greatest.
pub fn av1_light_obus(light: &HdrLight) -> Vec<u8> {
    let mut out = Vec::new();
    let mut add = |kind: u64, fields: &[u8]| {
        // obu_has_size_field; metadata_type, the fields and trailing_bits( ), under 128 bytes.
        out.extend([OBU_METADATA << 3 | 0b10, fields.len() as u8 + 2, kind as u8]);
        out.extend_from_slice(fields);
        out.push(0x80);
    };
    if let Some(m) = light.mastering {
        let steps = |v: u16| {
            let fixed = (u32::from(v) * 65_536 + 25_000) / 50_000;
            u16::try_from(fixed).unwrap_or(u16::MAX).to_be_bytes()
        };
        let light = |v: u64, unit: u64| {
            let fixed = (v.saturating_mul(unit).saturating_add(5_000)) / 10_000;
            u32::try_from(fixed).unwrap_or(u32::MAX).to_be_bytes()
        };
        let places = m.primaries.into_iter().chain([m.white]).flatten();
        let mut fields: Vec<u8> = places.flat_map(steps).collect();
        fields.extend(light(m.max_luminance, 256));
        fields.extend(light(m.min_luminance, 16_384));
        add(HDR_MDCV, &fields);
    }
    if let Some(c) = light.content {
        let fields = [c.max_cll, c.max_fall].map(u16::to_be_bytes);
        add(HDR_CLL, fields.as_flattened());
    }
    out
}

/// The HDR light an atom of an MP4 sample description gives, if `kind` is one that does: `mdcv`
/// and `clli` hold what H.265's SEI messages do; `SmDm` and `CoLL`, after a version of 0 and
/// flags, the same with the mastering display in AV1's order and units. One too short for its
/// fields, or of another version, gives nothing.
pub fn mp4_light(kind: [u8; 4], data: &[u8]) -> HdrLight {
    let versioned = || data.strip_prefix(&[0]).and_then(|d| d.get(3..));
    let mut light = HdrLight::default();
    match &kind {
        b"mdcv" => light.mastering = mastering(data, |max, min| (max.into(), min.into())),
        b"clli" => light.content = content_light(data),
        b"SmDm" => light.mastering = versioned().and_then(fixed_point_mastering),
        b"CoLL" => light.content = versioned().and_then(content_light),
        _ => {}
    }
    light
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod written;
