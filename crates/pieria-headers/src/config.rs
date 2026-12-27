//! H.264's and HEVC's configuration records, as MP4 (`avcC`, `hvcC`) and Matroska
//! (`CodecPrivate`) carry them. Their layout was learned by observation, not from the paid
//! standard that defines them: `docs/observations/avc-hevc-configuration-records.md` says what
//! was observed and how each field read here was confirmed. Fields that couldn't be confirmed
//! are read past, not interpreted.

use pieria_core::{Error, Limits};

use crate::invalid;

/// What an H.264 configuration record holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvcConfig {
    /// The profile, as in the SPS.
    pub profile_idc: u8,
    /// The constraint flags, as in the SPS.
    pub constraint_flags: u8,
    /// The level, as in the SPS.
    pub level_idc: u8,
    /// How many bytes give each NAL unit's size in the samples.
    pub nal_length_size: u8,
    /// The sequence parameter sets, as whole NAL units.
    pub sps: Vec<Vec<u8>>,
    /// The picture parameter sets, as whole NAL units.
    pub pps: Vec<Vec<u8>>,
    /// Chroma format and luma and chroma bit depths, which records of the High profiles add.
    pub chroma_and_depths: Option<(u8, u8, u8)>,
}

/// What an HEVC configuration record holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HevcConfig {
    /// The general part of the SPS's profile, tier and level, as its 12 bytes.
    pub profile_tier_level: [u8; 12],
    /// 0 monochrome, 1 4:2:0, 2 4:2:2, 3 4:4:4.
    pub chroma_format_idc: u8,
    /// Bits per luma sample.
    pub bit_depth_luma: u8,
    /// Bits per chroma sample.
    pub bit_depth_chroma: u8,
    /// How many temporal sub-layers the stream has.
    pub temporal_layers: u8,
    /// How many bytes give each NAL unit's size in the samples.
    pub nal_length_size: u8,
    /// The NAL units, grouped by type.
    pub arrays: Vec<NalArray>,
}

/// One group of NAL units of the same type in an HEVC configuration record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NalArray {
    /// Their NAL unit type: 32 VPS, 33 SPS, 34 PPS, 39 SEI…
    pub nal_type: u8,
    /// The group's first flag bit, kept as written: set for parameter sets in MP4 files,
    /// clear in Matroska ones, in the files observed.
    pub flag: bool,
    /// The NAL units.
    pub units: Vec<Vec<u8>>,
}

impl HevcConfig {
    /// The NAL units of `nal_type` the record holds.
    pub fn units(&self, nal_type: u8) -> impl Iterator<Item = &[u8]> {
        self.arrays
            .iter()
            .filter(move |a| a.nal_type == nal_type)
            .flat_map(|a| a.units.iter().map(Vec::as_slice))
    }
}

/// Reads an H.264 configuration record.
pub fn parse_avc_config(data: &[u8]) -> Result<AvcConfig, Error> {
    let mut r = Bytes::new(data);
    version(r.u8()?)?;
    let (profile_idc, constraint_flags, level_idc) = (r.u8()?, r.u8()?, r.u8()?);
    let nal_length_size = (r.u8()? & 0x03) + 1;
    let sps_count = usize::from(r.u8()? & 0x1F);
    let sps = r.units(sps_count)?;
    let pps_count = usize::from(r.u8()?);
    let pps = r.units(pps_count)?;
    let chroma_and_depths = if r.is_empty() {
        None
    } else {
        let fields = (r.u8()? & 0x03, (r.u8()? & 0x07) + 8, (r.u8()? & 0x07) + 8);
        let more = usize::from(r.u8()?);
        r.units(more)?;
        Some(fields)
    };
    Ok(AvcConfig {
        profile_idc,
        constraint_flags,
        level_idc,
        nal_length_size,
        sps,
        pps,
        chroma_and_depths,
    })
}

/// [`write_avc_config_of`] around one sequence and one picture parameter set.
pub fn write_avc_config(sps: &[u8], pps: &[u8]) -> Result<Vec<u8>, Error> {
    write_avc_config_of(&[sps], &[pps])
}

/// Writes an H.264 configuration record around the sequence and picture parameter sets of a
/// stream (whole NAL units with their headers), for samples whose NAL units each follow a 4-byte
/// length, laid out as `docs/observations/avc-hevc-configuration-records.md` records the
/// records observed, the High profiles' four further bytes included. The profile, level and
/// further bytes are the first sequence parameter set's. Refused: no sets of a kind, more than
/// their count can say (31 and 255), a set longer than its 16-bit length can say, or a first
/// sequence parameter set too short for its profile and level.
pub fn write_avc_config_of(sps: &[&[u8]], pps: &[&[u8]]) -> Result<Vec<u8>, Error> {
    let first = *sps
        .first()
        .ok_or(invalid("H.264 without a sequence parameter set"))?;
    let [_, profile, constraints, level, ..] = *first else {
        return Err(invalid(
            "a sequence parameter set too short for its profile",
        ));
    };
    let many = || invalid("more parameter sets than a record can count");
    let sequences = u8::try_from(sps.len()).ok().filter(|&n| n < 32);
    let pictures = u8::try_from(pps.len()).map_err(|_| many())?;
    if pictures == 0 {
        return Err(invalid("H.264 without a picture parameter set"));
    }
    let sequences = 0xE0 | sequences.ok_or_else(many)?;
    let mut out = vec![1, profile, constraints, level, 0xFF, sequences];
    units(&mut out, sps)?;
    out.push(pictures);
    units(&mut out, pps)?;
    if matches!(profile, 100 | 110 | 122 | 244) {
        let s = crate::h264::parse_sps(first)?;
        let depth = |bits: u32| u8::try_from(bits.saturating_sub(8)).unwrap_or(0) & 0x07;
        out.extend_from_slice(&[
            0xFC | (u8::try_from(s.chroma_format_idc).unwrap_or(1) & 0x03),
            0xF8 | depth(s.bit_depth_luma),
            0xF8 | depth(s.bit_depth_chroma),
            0,
        ]);
    }
    Ok(out)
}

/// Appends parameter sets to a record, each after its 16-bit length.
fn units(out: &mut Vec<u8>, sets: &[&[u8]]) -> Result<(), Error> {
    for unit in sets {
        let len = u16::try_from(unit.len())
            .map_err(|_| invalid("a parameter set too long for its record"))?;
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(unit);
    }
    Ok(())
}

/// [`write_hevc_config_of`] around one video, one sequence and one picture parameter set.
pub fn write_hevc_config(
    vps: &[u8],
    sps: &[u8],
    pps: &[u8],
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    write_hevc_config_of([&[vps], &[sps], &[pps]], limits)
}

/// Writes an HEVC configuration record around a stream's video, sequence and picture parameter
/// sets (whole NAL units with their headers), for samples whose NAL units each follow a 4-byte
/// length, laid out as `docs/observations/avc-hevc-configuration-records.md` records ffmpeg's
/// MP4 records for an `hvc1` sample entry: the general profile, tier and level, chroma format,
/// bit depths, sub-layers and nesting flag from the sequence parameter set, its VUI's minimum
/// spatial segmentation, and the parallelism the picture parameter set allows, each set in an
/// array marked complete. All but the arrays come from the first set of each kind. A kind without
/// a set, a first set that doesn't read, or a set longer than its 16-bit length can say, is
/// refused.
pub fn write_hevc_config_of(sets: [&[&[u8]]; 3], limits: &Limits) -> Result<Vec<u8>, Error> {
    let [Some(vps), Some(sps), Some(pps)] = sets.map(|s| s.first().copied()) else {
        return Err(invalid("HEVC without a parameter set of each kind"));
    };
    crate::hevc::video_id(vps)?;
    let s = crate::hevc::parse_sequence(sps, limits)?;
    let p = crate::hevc::parse_picture(pps, &s)?;
    let segmentation = s
        .vui
        .as_ref()
        .and_then(|v| v.restriction)
        .map_or(0, |r| r.min_spatial_segmentation_idc & 0x0FFF);
    // Observed: unknown (0) without a segmentation, else slices (1), tiles (2), wavefronts (3),
    // or unknown again with both tiles and wavefronts.
    let parallelism = match (
        segmentation,
        p.tiles.is_some(),
        p.entropy_coding_sync_enabled,
    ) {
        (0, ..) | (_, true, true) => 0,
        (_, false, false) => 1,
        (_, true, false) => 2,
        (_, false, true) => 3,
    };
    let [high, low] = segmentation.to_be_bytes();
    let mut out = vec![1];
    out.extend_from_slice(&s.profile_tier_level.general_bytes());
    out.extend_from_slice(&[
        0xF0 | high,
        low,
        0xFC | parallelism,
        0xFC | (s.chroma_format_idc & 0x03),
        0xF8 | (s.bit_depth_luma_minus8 & 0x07),
        0xF8 | (s.bit_depth_chroma_minus8 & 0x07),
        0,
        0,
        ((s.sps_max_sub_layers_minus1 & 0x07) + 1) << 3
            | u8::from(s.sps_temporal_id_nesting) << 2
            | 0x03,
        3,
    ]);
    for (nal_type, sets) in (32u8..).zip(sets) {
        let count = u16::try_from(sets.len())
            .map_err(|_| invalid("more parameter sets than a record can count"))?;
        out.push(0x80 | nal_type);
        out.extend_from_slice(&count.to_be_bytes());
        units(&mut out, sets)?;
    }
    Ok(out)
}

/// Reads an HEVC configuration record.
pub fn parse_hevc_config(data: &[u8]) -> Result<HevcConfig, Error> {
    let mut r = Bytes::new(data);
    version(r.u8()?)?;
    let profile_tier_level = r.array::<12>()?;
    r.array::<3>()?; // not interpreted
    let chroma_format_idc = r.u8()? & 0x03;
    let bit_depth_luma = (r.u8()? & 0x07) + 8;
    let bit_depth_chroma = (r.u8()? & 0x07) + 8;
    r.array::<2>()?; // not interpreted
    let layers = r.u8()?;
    let count = r.u8()?;
    let mut arrays = Vec::new();
    for _ in 0..count {
        let head = r.u8()?;
        let n = usize::from(u16::from_be_bytes(r.array()?));
        arrays.push(NalArray {
            nal_type: head & 0x3F,
            flag: head & 0x80 != 0,
            units: r.units(n)?,
        });
    }
    Ok(HevcConfig {
        profile_tier_level,
        chroma_format_idc,
        bit_depth_luma,
        bit_depth_chroma,
        temporal_layers: (layers >> 3) & 0x07,
        nal_length_size: (layers & 0x03) + 1,
        arrays,
    })
}

/// Every record observed was version 1.
fn version(v: u8) -> Result<(), Error> {
    if v != 1 {
        return Err(Error::Unsupported {
            at: 0,
            what: "a configuration record version other than 1",
        });
    }
    Ok(())
}

/// Reads a record's bytes in order.
struct Bytes<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bytes<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let slice = self.take(N)?;
        <[u8; N]>::try_from(slice).map_err(|_| short(self.data.len()))
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(u8::from_be_bytes(self.array()?))
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(n).ok_or(short(self.data.len()))?;
        let slice = self.data.get(self.pos..end).ok_or(short(self.data.len()))?;
        self.pos = end;
        Ok(slice)
    }

    /// `count` units, each a 16-bit length and that many bytes. Each takes at least two bytes,
    /// so a count the record can't hold is refused before anything is allocated for it.
    fn units(&mut self, count: usize) -> Result<Vec<Vec<u8>>, Error> {
        if count.saturating_mul(2) > self.data.len().saturating_sub(self.pos) {
            return Err(invalid(
                "a configuration record with more units than it holds",
            ));
        }
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let n = usize::from(u16::from_be_bytes(self.array()?));
            out.push(self.take(n)?.to_vec());
        }
        Ok(out)
    }
}

fn short(len: usize) -> Error {
    Error::Truncated {
        at: u64::try_from(len).unwrap_or(u64::MAX),
    }
}

#[cfg(test)]
mod tests;
