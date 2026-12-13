//! H.265 for the Vulkan encoder: its levels (ITU-T H.265 tables A.8 and A.9, as the VA-API
//! encoder's), and the block sizes and tools chosen from what a driver says it takes.

use super::{EncodeError, Level, unsupported};

/// Tables A.8 and A.9 for the Main tier, levels 1 to 6.2: `general_level_idc` (thirty times the
/// level), MaxLumaPs (samples a picture), MaxLumaSr (samples a second) and MaxBR (in 1,000
/// bit/s, `BrVclFactor` being 1,000 for Main and Main 10, table A.10). A level's place in the
/// table is its number in the Vulkan video headers' `StdVideoH265LevelIdc`.
pub const LEVELS: [(u8, u64, u64, u64); 13] = [
    (30, 36_864, 552_960, 128),
    (60, 122_880, 3_686_400, 1_500),
    (63, 245_760, 7_372_800, 3_000),
    (90, 552_960, 16_588_800, 6_000),
    (93, 983_040, 33_177_600, 10_000),
    (120, 2_228_224, 66_846_720, 12_000),
    (123, 2_228_224, 133_693_440, 20_000),
    (150, 8_912_896, 267_386_880, 25_000),
    (153, 8_912_896, 534_773_760, 40_000),
    (156, 8_912_896, 1_069_547_520, 60_000),
    (180, 35_651_584, 1_069_547_520, 60_000),
    (183, 35_651_584, 2_139_095_040, 120_000),
    (186, 35_651_584, 4_278_190_080, 240_000),
];

/// The lowest Main-tier level, no higher than the device's `max_level` (numbered as
/// `StdVideoH265LevelIdc`), whose limits a `coded` picture at `frame_rate` and a peak of
/// `max_bitrate` bit/s fit: picture size, width and height (each at most the square root of
/// eight times MaxLumaPs, A.4.1), samples a second and bitrate.
pub fn level(
    coded: [u32; 2],
    frame_rate: [u32; 2],
    max_bitrate: u64,
    max_level: u32,
) -> Result<Level, EncodeError> {
    let [width, height] = coded.map(u64::from);
    let [num, den] = frame_rate.map(u64::from);
    let samples = width * height;
    LEVELS
        .iter()
        .zip(0u32..)
        .take_while(|&(_, std)| std <= max_level)
        .find(|&(&(_, max_ps, max_sr, max_br), _)| {
            samples <= max_ps
                && width * width <= 8 * max_ps
                && height * height <= 8 * max_ps
                && samples * num <= max_sr * den
                && max_bitrate <= max_br * 1_000
        })
        .map(|(&(idc, ..), std)| Level { std, idc })
        .ok_or_else(|| {
            unsupported(
                "no H.265 level the device offers takes this picture size, frame rate and bitrate"
                    .to_owned(),
            )
        })
}

/// What a device's driver answered about H.265 encoding beyond [`super::EncoderCaps`]:
/// `VkVideoEncodeH265CapabilitiesKHR`'s block sizes and the syntax it lets Pieria set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct H265Caps {
    /// `ctbSizes`: 16, 32 and 64 in bits 0 to 2.
    pub ctb_sizes: u32,
    /// `transformBlockSizes`: 4, 8, 16 and 32 in bits 0 to 3.
    pub transform_block_sizes: u32,
    /// `stdSyntaxFlags`: the `VkVideoEncodeH265StdFlagBitsKHR` the driver honours.
    pub std_syntax_flags: u32,
}

/// `VK_VIDEO_ENCODE_H265_STD_SAMPLE_ADAPTIVE_OFFSET_ENABLED_FLAG_SET_BIT_KHR`.
pub const STD_SAO: u32 = 0x2;
/// `VK_VIDEO_ENCODE_H265_STD_SPS_TEMPORAL_MVP_ENABLED_FLAG_SET_BIT_KHR`.
pub const STD_TEMPORAL_MVP: u32 = 0x10;

/// The block sizes and tools of a stream, as its SPS gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tools {
    /// `CtbLog2SizeY`: 4 to 6.
    pub log2_ctb: u8,
    /// `MinCbLog2SizeY`: 3 up to `log2_ctb`.
    pub log2_min_cb: u8,
    /// `MinTbLog2SizeY`, from 2, below `log2_min_cb`.
    pub log2_min_tb: u8,
    /// `MaxTbLog2SizeY`, up to 5 and `log2_ctb`.
    pub log2_max_tb: u8,
    /// `max_transform_hierarchy_depth_inter` and `_intra`: as deep as the sizes allow.
    pub depth: u8,
    /// Asymmetric motion partitions.
    pub amp: bool,
    /// Sample adaptive offset.
    pub sao: bool,
    /// Temporal motion vector prediction.
    pub temporal_mvp: bool,
}

/// The tools for a driver that answered `caps`: its largest coding tree block up to 64, coding
/// blocks from 8 (or just above its smallest transform), its transforms within 4 to 32, and SAO
/// and temporal motion vector prediction where it lets Pieria turn them on, as the VA-API
/// encoder chooses; but transform trees as deep as the sizes allow, not two deep as there:
/// NVIDIA's driver splits transforms that deep whatever the SPS says, and a stream whose SPS
/// allows less can't be read (`docs/observations/vulkan-h265-encode.md`).
pub fn tools(caps: &H265Caps) -> Result<Tools, EncodeError> {
    let largest = |bits: u32, first: u8| {
        (0..32u8)
            .rev()
            .find(|&i| bits >> i & 1 == 1)
            .map(|i| i + first)
    };
    let smallest =
        |bits: u32, first: u8| (0..32u8).find(|&i| bits >> i & 1 == 1).map(|i| i + first);
    let log2_ctb = largest(caps.ctb_sizes & 0x7, 4)
        .ok_or_else(|| unsupported("the device offers no coding tree block size".to_owned()))?;
    let log2_min_tb = smallest(caps.transform_block_sizes & 0xf, 2)
        .ok_or_else(|| unsupported("the device offers no transform size".to_owned()))?;
    let log2_max_tb = largest(caps.transform_block_sizes & 0xf, 2)
        .unwrap_or(log2_min_tb)
        .min(log2_ctb);
    let log2_min_cb = 3.max(log2_min_tb + 1);
    if log2_min_cb > log2_ctb || log2_max_tb < log2_min_tb {
        return Err(unsupported(
            "the device's block sizes are ones no H.265 stream can have".to_owned(),
        ));
    }
    Ok(Tools {
        log2_ctb,
        log2_min_cb,
        log2_min_tb,
        log2_max_tb,
        depth: log2_ctb - log2_min_tb,
        // NVIDIA's driver turns them on whatever it's given.
        amp: true,
        sao: caps.std_syntax_flags & STD_SAO != 0,
        temporal_mvp: caps.std_syntax_flags & STD_TEMPORAL_MVP != 0,
    })
}

#[cfg(test)]
mod tests;
