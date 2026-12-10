//! HEVC's profile, tier and level (ITU-T H.265, 7.3.3 and 7.4.4), as video and sequence
//! parameter sets carry them.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::byte;

/// A profile and tier: `general_*` or one sub-layer's `sub_layer_*` fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    /// `profile_space`, 0 for every profile H.265 defines.
    pub profile_space: u8,
    /// `tier_flag`: the High tier.
    pub tier_flag: bool,
    /// `profile_idc`: 1 Main, 2 Main 10, 3 Main Still Picture, 4 format range extensions…
    pub profile_idc: u8,
    /// `profile_compatibility_flag[j]`, flag 0 in the top bit.
    pub compatibility_flags: u32,
    /// `progressive_source_flag`.
    pub progressive_source: bool,
    /// `interlaced_source_flag`.
    pub interlaced_source: bool,
    /// `non_packed_constraint_flag`.
    pub non_packed_constraint: bool,
    /// `frame_only_constraint_flag`.
    pub frame_only_constraint: bool,
    /// The 43 bits after those flags, whose meaning depends on the profile (the range
    /// extensions' constraint flags, or reserved bits), first bit in bit 42.
    pub constraint_bits: u64,
    /// The bit after them: `inbld_flag` for the profiles that have it, else reserved.
    pub inbld_flag: bool,
}

impl Profile {
    /// Whether the profile is `idc` or the stream says it conforms to it.
    pub fn conforms_to(&self, idc: u8) -> bool {
        self.profile_idc == idc
            || (idc < 32 && self.compatibility_flags & (1u32 << (31 - u32::from(idc))) != 0)
    }
}

/// A sub-layer's own profile and level, each if sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SubLayer {
    /// Its profile, if `sub_layer_profile_present_flag` is set.
    pub profile: Option<Profile>,
    /// `sub_layer_level_idc`, if `sub_layer_level_present_flag` is set.
    pub level_idc: Option<u8>,
}

/// `profile_tier_level( 1, maxNumSubLayersMinus1 )`: the general profile, tier and level, and
/// those of each sub-layer below the highest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileTierLevel {
    /// The general profile and tier.
    pub general: Profile,
    /// `general_level_idc`: the level times thirty, 153 for level 5.1.
    pub general_level_idc: u8,
    /// Each sub-layer below the highest, lowest first: `maxNumSubLayersMinus1` of them.
    pub sub_layers: Vec<SubLayer>,
}

impl ProfileTierLevel {
    /// The general profile, tier and level as the 12 bytes they take in the bitstream: the 88
    /// bits of the profile and tier, then `general_level_idc`.
    pub fn general_bytes(&self) -> [u8; 12] {
        let g = &self.general;
        let flags = [
            g.progressive_source,
            g.interlaced_source,
            g.non_packed_constraint,
            g.frame_only_constraint,
        ]
        .iter()
        .fold(0u64, |bits, &f| (bits << 1) | u64::from(f));
        let rest = (flags << 44) | ((g.constraint_bits & ((1 << 43) - 1)) << 1);
        let [_, _, r0, r1, r2, r3, r4, r5] = (rest | u64::from(g.inbld_flag)).to_be_bytes();
        let [c0, c1, c2, c3] = g.compatibility_flags.to_be_bytes();
        let first =
            (g.profile_space & 0x03) << 6 | u8::from(g.tier_flag) << 5 | (g.profile_idc & 0x1F);
        [
            first,
            c0,
            c1,
            c2,
            c3,
            r0,
            r1,
            r2,
            r3,
            r4,
            r5,
            self.general_level_idc,
        ]
    }
}

/// Reads `profile_tier_level( 1, max_sub_layers_minus1 )`; `max_sub_layers_minus1` is at most 7,
/// as a 3-bit field gives it.
pub(crate) fn read(
    r: &mut BitReader<'_>,
    max_sub_layers_minus1: u8,
) -> Result<ProfileTierLevel, Error> {
    let general = profile(r)?;
    let general_level_idc = byte(r)?;
    let count = usize::from(max_sub_layers_minus1.min(7));
    let mut present = Vec::with_capacity(count);
    for _ in 0..count {
        present.push((r.read_bit()?, r.read_bit()?));
    }
    if count > 0 {
        r.skip_bits(2 * (8 - count as u64))?; // reserved_zero_2bits
    }
    let mut sub_layers = Vec::with_capacity(count);
    for (has_profile, has_level) in present {
        let profile = if has_profile { Some(profile(r)?) } else { None };
        let level_idc = if has_level { Some(byte(r)?) } else { None };
        sub_layers.push(SubLayer { profile, level_idc });
    }
    Ok(ProfileTierLevel {
        general,
        general_level_idc,
        sub_layers,
    })
}

/// The 88 bits of a profile and tier: the fields before the level.
fn profile(r: &mut BitReader<'_>) -> Result<Profile, Error> {
    let profile_space = u8::try_from(r.read_bits(2)?).unwrap_or(0);
    let tier_flag = r.read_bit()?;
    let profile_idc = u8::try_from(r.read_bits(5)?).unwrap_or(0);
    let compatibility_flags = u32::try_from(r.read_bits(32)?).unwrap_or(0);
    Ok(Profile {
        profile_space,
        tier_flag,
        profile_idc,
        compatibility_flags,
        progressive_source: r.read_bit()?,
        interlaced_source: r.read_bit()?,
        non_packed_constraint: r.read_bit()?,
        frame_only_constraint: r.read_bit()?,
        constraint_bits: r.read_bits(43)?,
        inbld_flag: r.read_bit()?,
    })
}
