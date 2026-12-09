//! H.264's levels (ITU-T H.264, table A-1) and the pictures of a closed segment: an IDR picture,
//! then P pictures each referring to the one before, kept in two DPB slots used in turn.

use super::{EncodeError, unsupported};

/// An H.264 level: its number in the Vulkan video headers' `StdVideoH264LevelIdc` (0 for 1.0
/// up to 18 for 6.2) and its `level_idc` (ten times the level).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    /// `StdVideoH264LevelIdc`.
    pub std: u32,
    /// `level_idc`: 40 for level 4.0.
    pub idc: u8,
}

/// Table A-1's limits for each level from 1.0 to 6.2, leaving out 1b: `level_idc`, MaxMBPS
/// (macroblocks per second), MaxFS (macroblocks per frame) and MaxBR (in 1,000 bit/s for the
/// Baseline, Main and Extended profiles; High's are 1.25 times as many, table A-2).
pub const LEVELS: [(u8, u32, u32, u32); 19] = [
    (10, 1_485, 99, 64),
    (11, 3_000, 396, 192),
    (12, 6_000, 396, 384),
    (13, 11_880, 396, 768),
    (20, 11_880, 396, 2_000),
    (21, 19_800, 792, 4_000),
    (22, 20_250, 1_620, 4_000),
    (30, 40_500, 1_620, 10_000),
    (31, 108_000, 3_600, 14_000),
    (32, 216_000, 5_120, 20_000),
    (40, 245_760, 8_192, 20_000),
    (41, 245_760, 8_192, 50_000),
    (42, 522_240, 8_704, 50_000),
    (50, 589_824, 22_080, 135_000),
    (51, 983_040, 36_864, 240_000),
    (52, 2_073_600, 36_864, 240_000),
    (60, 4_177_920, 139_264, 240_000),
    (61, 8_355_840, 139_264, 480_000),
    (62, 16_711_680, 139_264, 800_000),
];

/// High profile's bits per second for each unit of MaxBR (table A-2, `cpbBrVclFactor`).
const HIGH_BITRATE_FACTOR: u64 = 1_250;

/// The lowest level, no higher than the device's `max_level`, whose limits a `coded` picture at
/// `frame_rate` and a peak of `max_bitrate` bit/s (0 for none) fit: frame size, the frame's
/// width and height (each at most the square root of eight times MaxFS, clause A.3.1),
/// macroblocks per second and bitrate.
pub(super) fn level(
    coded: [u32; 2],
    frame_rate: [u32; 2],
    max_bitrate: u64,
    max_level: u32,
) -> Result<Level, EncodeError> {
    let [width, height] = coded.map(|size| u64::from(size / 16));
    let [num, den] = frame_rate.map(u64::from);
    let frame = width * height;
    LEVELS
        .iter()
        .zip(0u32..)
        .take_while(|&(_, std)| std <= max_level)
        .find(|&(&(_, max_mbps, max_fs, max_br), _)| {
            let max_fs = u64::from(max_fs);
            frame <= max_fs
                && width * width <= 8 * max_fs
                && height * height <= 8 * max_fs
                && frame * num <= u64::from(max_mbps) * den
                && max_bitrate <= u64::from(max_br) * HIGH_BITRATE_FACTOR
        })
        .map(|(&(idc, ..), std)| Level { std, idc })
        .ok_or_else(|| {
            unsupported(
                "no H.264 level the device offers takes this picture size, frame rate and bitrate"
                    .to_owned(),
            )
        })
}

/// The smallest of 4 to 16 whose power of two is more than `count`, for `frame_num` and
/// picture order count fields that don't wrap within a segment.
pub(super) fn log2_at_least(count: u64) -> u8 {
    (4u8..16).find(|&bits| count < 1 << bits).unwrap_or(16)
}

/// How one picture of a segment is coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture {
    /// Whether it's the segment's IDR picture; the rest are P pictures.
    pub idr: bool,
    /// `frame_num`.
    pub frame_num: u32,
    /// Its picture order count: twice its place in the segment, as for frames in order.
    pub poc: i32,
    /// `idr_pic_id`, which differs between consecutive IDR pictures (clause 7.4.3).
    pub idr_pic_id: u16,
    /// The DPB slot its reconstruction goes to.
    pub setup_slot: u8,
    /// The DPB slot of the picture it refers to, for a P picture.
    pub reference_slot: Option<u8>,
}

/// The picture at `position` (from 0) of segment number `segment`, in a stream whose
/// `frame_num` field has `log2_max_frame_num` bits.
pub fn picture(position: u32, segment: u64, log2_max_frame_num: u8) -> Picture {
    let max_frame_num = 1u64 << log2_max_frame_num.min(16);
    let slot = |p: u32| u8::from(p % 2 == 1);
    Picture {
        idr: position == 0,
        frame_num: u32::try_from(u64::from(position) % max_frame_num).unwrap_or(0),
        poc: i32::try_from(2 * u64::from(position)).unwrap_or(i32::MAX),
        idr_pic_id: u16::try_from(segment % 65_536).unwrap_or(0),
        setup_slot: slot(position),
        reference_slot: position.checked_sub(1).map(slot),
    }
}
