//! Dolby Vision's configuration, from Dolby's free specifications: the record in MP4's `dvcC` and
//! `dvvC` boxes (Dolby Vision Streams Within the ISO Base Media File Format, v2.8, 3.2), and the
//! descriptor in an MPEG-2 transport stream's program map (Dolby Vision Streams Within the MPEG-2
//! Transport Stream Format, v1.2, 3.1).
//!
//! Matroska carries the same record as a track's block addition mapping: in the files observed,
//! its `BlockAddIDType` is the box's name read as a big-endian number (`dvvC` is 0x6476_7643)
//! and its `BlockAddIDExtraData` is the record.

use pieria_core::Error;

pub mod rpu;

/// The descriptor tag of Dolby Vision's transport stream descriptor.
pub const TS_DESCRIPTOR_TAG: u8 = 0xB0;

/// What a Dolby Vision configuration record holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DolbyVisionConfig {
    /// The specification version the stream follows: 1, or 3 for profile 20.
    pub version_major: u8,
    /// 0.
    pub version_minor: u8,
    /// The profile: 5, 7, 8 (HEVC), 9 (AVC), 10 (AV1), 20 (MV-HEVC)…
    pub profile: u8,
    /// The level.
    pub level: u8,
    /// Whether the track carries the reference processing unit (the dynamic metadata).
    pub rpu_present: bool,
    /// Whether the track carries an enhancement layer.
    pub el_present: bool,
    /// Whether the track carries a base layer.
    pub bl_present: bool,
    /// Which standard a player without Dolby Vision can decode the base layer to, 0 for none:
    /// the second number in names such as 8.1 and 8.4. Dolby's Profiles and Levels document
    /// lists them; Apple's encoder gave 4 for an HLG base layer.
    pub bl_signal_compatibility_id: u8,
    /// Metadata compression: 0 none, 1 limited, 3 extended.
    pub md_compression: u8,
}

/// What a Dolby Vision transport stream descriptor holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DolbyVisionDescriptor {
    /// The specification version the stream follows.
    pub version_major: u8,
    /// The minor version.
    pub version_minor: u8,
    /// The profile.
    pub profile: u8,
    /// The level.
    pub level: u8,
    /// Whether the stream carries the reference processing unit.
    pub rpu_present: bool,
    /// Whether the stream carries an enhancement layer.
    pub el_present: bool,
    /// Whether the stream carries a base layer.
    pub bl_present: bool,
    /// Without a base layer, the PID of the stream that carries it.
    pub dependency_pid: Option<u16>,
    /// What a player without Dolby Vision gets from the base layer.
    pub bl_signal_compatibility_id: u8,
}

/// The fields both forms start with.
struct Common {
    version_major: u8,
    version_minor: u8,
    profile: u8,
    level: u8,
    rpu_present: bool,
    el_present: bool,
    bl_present: bool,
}

/// Reads a Dolby Vision configuration record: a `dvcC` or `dvvC` box's body, or a Matroska
/// mapping's extra data. The record is 24 bytes; only its first five carry fields, and the
/// reserved bytes after them aren't required.
pub fn parse_config(data: &[u8]) -> Result<DolbyVisionConfig, Error> {
    let (common, rest) = common(data)?;
    let &last = rest.first().ok_or(short(data))?;
    Ok(DolbyVisionConfig {
        version_major: common.version_major,
        version_minor: common.version_minor,
        profile: common.profile,
        level: common.level,
        rpu_present: common.rpu_present,
        el_present: common.el_present,
        bl_present: common.bl_present,
        bl_signal_compatibility_id: last >> 4,
        md_compression: (last >> 2) & 0x03,
    })
}

/// Writes a Dolby Vision configuration record, the 24 bytes [`parse_config`] reads, its reserved
/// bits zero. Fields wider than the record holds are cut to their low bits.
pub fn write_config(c: &DolbyVisionConfig) -> [u8; 24] {
    let mut record = [0u8; 24];
    let level = c.level & 0x3F;
    let head = [
        c.version_major,
        c.version_minor,
        ((c.profile & 0x7F) << 1) | (level >> 5),
        ((level & 0x1F) << 3)
            | (u8::from(c.rpu_present) << 2)
            | (u8::from(c.el_present) << 1)
            | u8::from(c.bl_present),
        ((c.bl_signal_compatibility_id & 0x0F) << 4) | ((c.md_compression & 0x03) << 2),
    ];
    for (to, from) in record.iter_mut().zip(head) {
        *to = from;
    }
    record
}

/// Reads a Dolby Vision transport stream descriptor's body: what follows its tag and length.
pub fn parse_ts_descriptor(data: &[u8]) -> Result<DolbyVisionDescriptor, Error> {
    let (common, mut rest) = common(data)?;
    let mut dependency_pid = None;
    if !common.bl_present {
        let (pid, after) = rest.split_first_chunk::<2>().ok_or(short(data))?;
        dependency_pid = Some(u16::from_be_bytes(*pid) >> 3);
        rest = after;
    }
    let &last = rest.first().ok_or(short(data))?;
    Ok(DolbyVisionDescriptor {
        version_major: common.version_major,
        version_minor: common.version_minor,
        profile: common.profile,
        level: common.level,
        rpu_present: common.rpu_present,
        el_present: common.el_present,
        bl_present: common.bl_present,
        dependency_pid,
        bl_signal_compatibility_id: last >> 4,
    })
}

/// The version, profile, level and layer flags: 8, 8, 7, 6 and three 1-bit fields.
fn common(data: &[u8]) -> Result<(Common, &[u8]), Error> {
    let (head, rest) = data.split_first_chunk::<4>().ok_or(short(data))?;
    let [major, minor, profile_level, level_flags] = *head;
    let common = Common {
        version_major: major,
        version_minor: minor,
        profile: profile_level >> 1,
        level: ((profile_level & 0x01) << 5) | (level_flags >> 3),
        rpu_present: level_flags & 0x04 != 0,
        el_present: level_flags & 0x02 != 0,
        bl_present: level_flags & 0x01 != 0,
    };
    Ok((common, rest))
}

fn short(data: &[u8]) -> Error {
    Error::Truncated {
        at: u64::try_from(data.len()).unwrap_or(u64::MAX),
    }
}

#[cfg(test)]
mod tests;
