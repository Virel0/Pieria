//! How large a stream's decoded picture buffer is (A.3.1, A.3.2 and E.2.1), and what else its
//! sequence parameter set fixes for it.

use crate::h264::sps::{PicOrderCntType, Sps};

/// The most frames a decoded picture buffer holds (MaxDpbFrames is at most 16, A.3.1).
pub(super) const MOST_FRAMES: usize = 16;

/// What a sequence parameter set fixes for the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Params {
    /// The frames it holds: the DPB size.
    pub(super) frames: usize,
    /// Max(`max_num_ref_frames`, 1): the most frames kept for reference.
    pub(super) references: usize,
    /// `MaxFrameNum`.
    pub(super) max_frame_num: u32,
    /// `PicWidthInMbs` and `FrameHeightInMbs`.
    pub(super) size: (u32, u32),
    /// `bit_depth_luma_minus8` and `bit_depth_chroma_minus8`: pictures of another depth can't
    /// share a slot, nor be referred to.
    pub(super) depth: (u8, u8),
    /// Whether order counts are coded as LSBs, so frames inferred for gaps have none.
    pub(super) lsb_counts: bool,
}

impl Params {
    pub(super) fn new(sps: &Sps) -> Self {
        Self {
            frames: dpb_frames(sps),
            references: usize::from(sps.max_num_ref_frames).max(1),
            max_frame_num: sps.max_frame_num(),
            size: (sps.width_in_mbs(), sps.frame_height_in_mbs()),
            depth: (sps.bit_depth_luma_minus8, sps.bit_depth_chroma_minus8),
            lsb_counts: matches!(sps.pic_order_cnt, PicOrderCntType::Lsb { .. }),
        }
    }
}

/// The frames the decoded picture buffer of a stream under `sps` holds: the VUI's
/// `max_dec_frame_buffering` if it gives it, else MaxDpbFrames from the level and the picture's
/// size (A.3.1, A.3.2 and E.2.1); never fewer than the stream's reference frames, or than 1, nor
/// more than 16.
pub fn dpb_frames(sps: &Sps) -> usize {
    let restriction = sps.vui.as_ref().and_then(|v| v.restriction);
    let frames = match restriction {
        Some(r) => usize::try_from(r.max_dec_frame_buffering).unwrap_or(MOST_FRAMES),
        None if intra_profile(sps) => 0,
        None => max_dpb_frames(sps),
    };
    frames
        .max(usize::from(sps.max_num_ref_frames))
        .clamp(1, MOST_FRAMES)
}

/// The slots a GPU decoder needs for a stream under `sps`: one per frame the buffer holds, and
/// one for the picture being decoded. Slots [`super::Dpb`] gives are below this.
pub fn slot_count(sps: &Sps) -> usize {
    dpb_frames(sps) + 1
}

/// The intra profiles whose `max_dec_frame_buffering` is inferred as 0 (E.2.1): High 10, 4:2:2
/// and 4:4:4 Intra, and CAVLC 4:4:4 Intra, with `constraint_set3_flag`.
fn intra_profile(sps: &Sps) -> bool {
    matches!(sps.profile_idc, 44 | 86 | 100 | 110 | 122 | 244) && sps.constraint_flags & 0x10 != 0
}

/// The frames the level lets a stream under `sps` buffer, for a decoder holding its memory down:
/// MaxDpbFrames from table A-1, a level the table doesn't have taken as its largest (level 6.2's
/// MaxDpbMbs); never fewer than the stream's reference frames, or than 1, nor more than 16.
pub fn level_frames(sps: &Sps) -> usize {
    let frames = match max_dpb_frames(sps) {
        MOST_FRAMES => {
            let picture = sps.width_in_mbs().saturating_mul(sps.frame_height_in_mbs());
            usize::try_from(LARGEST_DPB_MBS.checked_div(picture).unwrap_or(0))
                .unwrap_or(MOST_FRAMES)
        }
        frames => frames,
    };
    frames
        .max(usize::from(sps.max_num_ref_frames))
        .clamp(1, MOST_FRAMES)
}

/// The largest MaxDpbMbs of table A-1, levels 6 to 6.2's.
const LARGEST_DPB_MBS: u32 = 696_320;

/// MaxDpbFrames: Min(MaxDpbMbs ÷ (PicWidthInMbs × FrameHeightInMbs), 16), with MaxDpbMbs from
/// table A-1; 16 for a level the table doesn't have.
fn max_dpb_frames(sps: &Sps) -> usize {
    let level_1b = sps.level_idc == 9
        || (sps.level_idc == 11
            && sps.constraint_flags & 0x10 != 0
            && matches!(sps.profile_idc, 66 | 77 | 88));
    let mbs: u32 = match sps.level_idc {
        _ if level_1b => 396,
        10 => 396,
        11 => 900,
        12 | 13 | 20 => 2_376,
        21 => 4_752,
        22 | 30 => 8_100,
        31 => 18_000,
        32 => 20_480,
        40 | 41 => 32_768,
        42 => 34_816,
        50 => 110_400,
        51 | 52 => 184_320,
        60..=62 => LARGEST_DPB_MBS,
        _ => return MOST_FRAMES,
    };
    let picture = sps.width_in_mbs().saturating_mul(sps.frame_height_in_mbs());
    usize::try_from(mbs.checked_div(picture).unwrap_or(0))
        .unwrap_or(MOST_FRAMES)
        .min(MOST_FRAMES)
}
