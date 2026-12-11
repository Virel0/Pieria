//! What an HEVC stream is coded with: the level (ITU-T H.265 tables A.8 and A.9), the block
//! sizes and the coding tools, chosen from what the driver says it takes.

use super::super::error::{EncodeError, unsupported};
use crate::ffi::ATTRIB_NOT_SUPPORTED;

/// The block sizes and tools of a stream, as the SPS and PPS give them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tools {
    /// `CtbLog2SizeY`: 4 to 6.
    pub(crate) log2_ctb: u8,
    /// `MinCbLog2SizeY`: 3 up to `log2_ctb`.
    pub(crate) log2_min_cb: u8,
    /// `MinTbLog2SizeY`, from 2.
    pub(crate) log2_min_tb: u8,
    /// `MaxTbLog2SizeY`, up to 5.
    pub(crate) log2_max_tb: u8,
    /// `max_transform_hierarchy_depth_inter`.
    pub(crate) depth_inter: u8,
    /// `max_transform_hierarchy_depth_intra`.
    pub(crate) depth_intra: u8,
    pub(crate) amp: bool,
    pub(crate) sao: bool,
    pub(crate) temporal_mvp: bool,
    pub(crate) strong_intra_smoothing: bool,
    pub(crate) sign_data_hiding: bool,
    pub(crate) constrained_intra_pred: bool,
    pub(crate) transform_skip: bool,
    pub(crate) cu_qp_delta: bool,
}

impl Default for Tools {
    /// What a driver that says nothing is asked for: 64x64 coding tree blocks, 8x8 coding
    /// blocks, 4x4 to 32x32 transforms two levels deep, SAO and temporal motion vector
    /// prediction.
    fn default() -> Self {
        Self {
            log2_ctb: 6,
            log2_min_cb: 3,
            log2_min_tb: 2,
            log2_max_tb: 5,
            depth_inter: 2,
            depth_intra: 2,
            amp: false,
            sao: true,
            temporal_mvp: true,
            strong_intra_smoothing: false,
            sign_data_hiding: false,
            constrained_intra_pred: false,
            transform_skip: false,
            cu_qp_delta: false,
        }
    }
}

/// `VA_FEATURE_*`: two bits a tool.
const SUPPORTED: u32 = 1;
const REQUIRED: u32 = 2;

/// Where each tool's two bits are in `VAConfigAttribValEncHEVCFeatures`.
mod feature {
    pub(super) const SEPARATE_COLOUR_PLANES: u32 = 0;
    pub(super) const SCALING_LISTS: u32 = 2;
    pub(super) const AMP: u32 = 4;
    pub(super) const SAO: u32 = 6;
    pub(super) const PCM: u32 = 8;
    pub(super) const TEMPORAL_MVP: u32 = 10;
    pub(super) const STRONG_INTRA_SMOOTHING: u32 = 12;
    pub(super) const DEPENDENT_SLICES: u32 = 14;
    pub(super) const SIGN_DATA_HIDING: u32 = 16;
    pub(super) const CONSTRAINED_INTRA_PRED: u32 = 18;
    pub(super) const TRANSFORM_SKIP: u32 = 20;
    pub(super) const CU_QP_DELTA: u32 = 22;
    pub(super) const WEIGHTED_PREDICTION: u32 = 24;
    pub(super) const TRANSQUANT_BYPASS: u32 = 26;
    pub(super) const DEBLOCKING_FILTER_DISABLE: u32 = 28;
}

/// Chooses the tools from the driver's `VAConfigAttribEncHEVCFeatures` and
/// `VAConfigAttribEncHEVCBlockSizes` answers ([`ATTRIB_NOT_SUPPORTED`] where it gave none).
/// A tool the driver supports is used where it helps (SAO, temporal motion vector prediction,
/// and QP deltas within coding units under rate control); one it requires is always used, and
/// one it requires that Pieria doesn't write is refused.
pub(crate) fn choose(
    features: u32,
    block_sizes: u32,
    rate_controlled: bool,
) -> Result<Tools, EncodeError> {
    let mut tools = sizes(block_sizes)?;
    tools.cu_qp_delta = rate_controlled;
    if features == ATTRIB_NOT_SUPPORTED {
        return Ok(tools);
    }
    let level = |at: u32| (features >> at) & 3;
    let required = |at: u32| level(at) == REQUIRED;
    let usable = |at: u32| matches!(level(at), SUPPORTED | REQUIRED);
    for (at, name) in [
        (feature::SEPARATE_COLOUR_PLANES, "separate colour planes"),
        (feature::SCALING_LISTS, "scaling lists"),
        (feature::PCM, "PCM blocks"),
        (feature::DEPENDENT_SLICES, "dependent slices"),
        (feature::WEIGHTED_PREDICTION, "weighted prediction"),
        (
            feature::TRANSQUANT_BYPASS,
            "transform and quantisation bypass",
        ),
        (
            feature::DEBLOCKING_FILTER_DISABLE,
            "the deblocking filter off",
        ),
    ] {
        if required(at) {
            return Err(unsupported(format!("the driver requires {name}")));
        }
    }
    tools.amp = required(feature::AMP);
    tools.sao = usable(feature::SAO);
    tools.temporal_mvp = usable(feature::TEMPORAL_MVP);
    tools.strong_intra_smoothing = required(feature::STRONG_INTRA_SMOOTHING);
    tools.sign_data_hiding = required(feature::SIGN_DATA_HIDING);
    tools.constrained_intra_pred = required(feature::CONSTRAINED_INTRA_PRED);
    tools.transform_skip = required(feature::TRANSFORM_SKIP);
    tools.cu_qp_delta =
        required(feature::CU_QP_DELTA) || (rate_controlled && usable(feature::CU_QP_DELTA));
    Ok(tools)
}

/// The block sizes within the driver's limits: the largest coding tree block up to 64, its
/// smallest coding block, transforms from 4 to 32 within its range, and transform trees two
/// deep or as near as it takes.
fn sizes(block_sizes: u32) -> Result<Tools, EncodeError> {
    let mut tools = Tools::default();
    if block_sizes == ATTRIB_NOT_SUPPORTED {
        return Ok(tools);
    }
    let field = |at: u32| u8::try_from((block_sizes >> at) & 3).unwrap_or(0);
    let max_ctb = field(0) + 3;
    let min_ctb = field(2) + 3;
    tools.log2_ctb = max_ctb.min(6);
    tools.log2_min_cb = field(4) + 3;
    tools.log2_max_tb = (field(6) + 2).min(5);
    tools.log2_min_tb = field(8) + 2;
    tools.depth_inter = 2u8.clamp(field(12), field(10).max(field(12)));
    tools.depth_intra = 2u8.clamp(field(16), field(14).max(field(16)));
    let fits = tools.log2_ctb >= min_ctb.max(4)
        && tools.log2_min_cb <= tools.log2_ctb
        && tools.log2_min_tb < tools.log2_min_cb
        && tools.log2_min_tb <= tools.log2_max_tb
        && tools.log2_max_tb <= tools.log2_ctb;
    if !fits {
        return Err(unsupported("block sizes no HEVC stream can have"));
    }
    Ok(tools)
}

/// Tables A.8 and A.9 for the Main tier, levels 1 to 6.2: `general_level_idc` (thirty times
/// the level), MaxLumaPs (samples a picture), MaxLumaSr (samples a second) and MaxBR (in
/// 1,000 bit/s, as `BrVclFactor` is 1,000 for Main and Main 10, table A.10).
pub(crate) const LEVELS: [(u8, u64, u64, u64); 13] = [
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

/// The lowest Main-tier level whose limits a `coded` picture at `frame_rate` and a peak of
/// `max_bitrate` bit/s fit: picture size, width and height (each at most the square root of
/// eight times MaxLumaPs, A.4.1), samples a second and bitrate.
pub(crate) fn level(
    coded: [u32; 2],
    frame_rate: [u32; 2],
    max_bitrate: u64,
) -> Result<u8, EncodeError> {
    let [width, height] = coded.map(u64::from);
    let [num, den] = frame_rate.map(u64::from);
    let samples = width * height;
    LEVELS
        .iter()
        .find(|&&(_, max_ps, max_sr, max_br)| {
            samples <= max_ps
                && width * width <= 8 * max_ps
                && height * height <= 8 * max_ps
                && samples * num <= max_sr * den
                && max_bitrate <= max_br * 1_000
        })
        .map(|&(idc, ..)| idc)
        .ok_or_else(|| unsupported("no HEVC level takes this picture size, frame rate and bitrate"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_lowest_level_that_fits() {
        assert_eq!(level([1920, 1088], [30, 1], 0), Ok(120));
        assert_eq!(level([1920, 1088], [60, 1], 0), Ok(123));
        assert_eq!(level([1920, 1088], [30, 1], 15_000_000), Ok(123));
        assert_eq!(level([3840, 2160], [60, 1], 0), Ok(153));
        assert_eq!(level([640, 360], [30, 1], 0), Ok(63));
        assert!(level([16_384, 16_384], [30, 1], 0).is_err());
    }

    #[test]
    fn keeps_to_the_drivers_block_sizes() {
        // Coding tree blocks of 32 only, coding blocks from 8, transforms 4 to 32, inter depth
        // 0 to 1, intra depth 0 to 3.
        let answer = 2 | 2 << 2 | 3 << 6 | 1 << 10 | 3 << 14;
        let tools = choose(ATTRIB_NOT_SUPPORTED, answer, false).unwrap();
        assert_eq!((tools.log2_ctb, tools.log2_min_cb), (5, 3));
        assert_eq!((tools.log2_min_tb, tools.log2_max_tb), (2, 5));
        assert_eq!((tools.depth_inter, tools.depth_intra), (1, 2));
        assert_eq!(
            choose(ATTRIB_NOT_SUPPORTED, ATTRIB_NOT_SUPPORTED, false),
            Ok(Tools::default())
        );
    }

    #[test]
    fn uses_what_the_driver_supports_and_requires() {
        let features = SUPPORTED << feature::SAO
            | REQUIRED << feature::AMP
            | SUPPORTED << feature::CU_QP_DELTA
            | REQUIRED << feature::TRANSFORM_SKIP;
        let tools = choose(features, ATTRIB_NOT_SUPPORTED, true).unwrap();
        assert!(tools.sao && tools.amp && tools.cu_qp_delta && tools.transform_skip);
        assert!(!tools.temporal_mvp && !tools.sign_data_hiding);
        let constant_qp = choose(features, ATTRIB_NOT_SUPPORTED, false).unwrap();
        assert!(!constant_qp.cu_qp_delta);
        let pcm = REQUIRED << feature::PCM;
        assert_eq!(
            choose(pcm, ATTRIB_NOT_SUPPORTED, false),
            Err(unsupported("the driver requires PCM blocks"))
        );
    }

    #[test]
    fn refuses_impossible_block_sizes() {
        // Coding blocks larger than the largest coding tree block.
        let answer = 3 << 4;
        assert!(choose(ATTRIB_NOT_SUPPORTED, answer, false).is_err());
    }
}
