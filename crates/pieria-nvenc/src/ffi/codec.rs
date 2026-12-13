//! The members of `NV_ENC_CONFIG`'s codec union Pieria sets for H.265 (`NV_ENC_CONFIG_HEVC`) and
//! AV1 (`NV_ENC_CONFIG_AV1`), from the same header as the rest of `ffi`. Both begin alike:
//! `level`, `tier`, the smallest and largest block sizes, one word of bit fields, then
//! `idrPeriod`; Pieria changes only the bit fields and the IDR period, and leaves the rest as the
//! driver's preset gave them. So rather than a structure of its own for each, the union's H.264
//! stand-in is read and written as the 32-bit words both lie in, without `unsafe`.

use super::{ConfigH264, Guid};

// The H.265 and AV1 codec and profile GUIDs.
#[rustfmt::skip]
pub(crate) const CODEC_HEVC: Guid =
    Guid::new(0x790c_dc88, 0x4522, 0x4d7b, [0x94, 0x25, 0xbd, 0xa9, 0x97, 0x5f, 0x76, 0x03]);
#[rustfmt::skip]
pub(crate) const CODEC_AV1: Guid =
    Guid::new(0x0a35_2289, 0x0aa7, 0x4759, [0x86, 0x2d, 0x5d, 0x15, 0xcd, 0x16, 0xd2, 0x54]);
#[rustfmt::skip]
pub(crate) const HEVC_PROFILE_MAIN: Guid =
    Guid::new(0xb514_c39a, 0xb55b, 0x40fa, [0x87, 0x8f, 0xf1, 0x25, 0x3b, 0x4d, 0xfd, 0xec]);
#[rustfmt::skip]
pub(crate) const HEVC_PROFILE_MAIN10: Guid =
    Guid::new(0xfa4d_2b6c, 0x3a5b, 0x411a, [0x80, 0x18, 0x0a, 0x3f, 0x5e, 0x3c, 0x9b, 0xe5]);
#[rustfmt::skip]
pub(crate) const AV1_PROFILE_MAIN: Guid =
    Guid::new(0x5f2a_39f5, 0xf14e, 0x4f95, [0x9a, 0x9e, 0xb7, 0x6d, 0x56, 0x8f, 0xcf, 0x97]);

/// The word of bit fields, at byte 16 of both members.
pub(crate) const FLAGS_WORD: usize = 4;
/// `idrPeriod`, at byte 20 of both members.
pub(crate) const IDR_PERIOD_WORD: usize = 5;

// NV_ENC_CONFIG_HEVC's bit fields, the first declared in the lowest bit.
pub(crate) const HEVC_OUTPUT_AUD: u32 = 1 << 4;
pub(crate) const HEVC_DISABLE_SPSPPS: u32 = 1 << 6;
pub(crate) const HEVC_REPEAT_SPSPPS: u32 = 1 << 7;
/// `chromaFormatIDC`, two bits.
pub(crate) const HEVC_CHROMA_FORMAT_SHIFT: u32 = 9;
/// `pixelBitDepthMinus8`, three bits.
pub(crate) const HEVC_BIT_DEPTH_SHIFT: u32 = 11;

// NV_ENC_CONFIG_AV1's bit fields.
pub(crate) const AV1_ANNEX_B: u32 = 1 << 0;
pub(crate) const AV1_DISABLE_SEQUENCE_HEADER: u32 = 1 << 4;
pub(crate) const AV1_REPEAT_SEQUENCE_HEADER: u32 = 1 << 5;
/// `chromaFormatIDC`, two bits.
pub(crate) const AV1_CHROMA_FORMAT_SHIFT: u32 = 7;
/// `inputPixelBitDepthMinus8`, three bits.
pub(crate) const AV1_INPUT_BIT_DEPTH_SHIFT: u32 = 12;
/// `pixelBitDepthMinus8`, three bits.
pub(crate) const AV1_BIT_DEPTH_SHIFT: u32 = 15;

/// A field of `bits` bits at `shift` set to `value`.
pub(crate) const fn field(value: u32, shift: u32, bits: u32) -> (u32, u32) {
    let mask = ((1 << bits) - 1) << shift;
    (mask, (value << shift) & mask)
}

impl ConfigH264 {
    /// The union's 32-bit word number `index`, of the 320 its H.264 member begins with.
    pub(crate) fn word(&self, index: usize) -> u32 {
        match index {
            0 => self.flags,
            1 => self.level,
            2 => self.idr_period,
            n => self
                .rest
                .get(n.wrapping_sub(3))
                .copied()
                .unwrap_or_default(),
        }
    }

    /// As [`ConfigH264::word`], to change; `None` past the 320th.
    pub(crate) fn word_mut(&mut self, index: usize) -> Option<&mut u32> {
        match index {
            0 => Some(&mut self.flags),
            1 => Some(&mut self.level),
            2 => Some(&mut self.idr_period),
            n => self.rest.get_mut(n.wrapping_sub(3)),
        }
    }

    /// Sets word `index` to `value`.
    pub(crate) fn set_word(&mut self, index: usize, value: u32) {
        if let Some(word) = self.word_mut(index) {
            *word = value;
        }
    }
}

// The H.265 and AV1 members' fields Pieria sets are where the header puts them (byte offsets on
// x86-64 Linux: `NV_ENC_CONFIG_HEVC`'s and `NV_ENC_CONFIG_AV1`'s bit fields at 16 and
// `idrPeriod` at 20), and both members fit in the union.
const _: () = {
    assert!(FLAGS_WORD * 4 == 16 && IDR_PERIOD_WORD * 4 == 20);
    assert!(size_of::<ConfigH264>() >= 1560 && size_of::<ConfigH264>() >= 1552);
};

#[cfg(test)]
mod tests;
