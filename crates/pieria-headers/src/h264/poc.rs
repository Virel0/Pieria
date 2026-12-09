//! Picture order counts (ITU-T H.264, clause 8.2.1), for each picture in decoding order.

use pieria_core::Error;

use super::slice::SliceHeader;
use super::sps::{PicOrderCntType, Sps};
use crate::invalid;

/// A picture's order counts: `TopFieldOrderCnt` and `BottomFieldOrderCnt`, a frame having
/// both and a field only its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PicOrderCnt {
    /// `TopFieldOrderCnt`, unless the picture is a bottom field.
    pub top: Option<i32>,
    /// `BottomFieldOrderCnt`, unless the picture is a top field.
    pub bottom: Option<i32>,
}

impl PicOrderCnt {
    /// `PicOrderCnt()` of the picture (8-1): the lower of a frame's two counts, or a field's.
    pub fn picture(&self) -> i32 {
        match (self.top, self.bottom) {
            (Some(top), Some(bottom)) => top.min(bottom),
            (Some(one), None) | (None, Some(one)) => one,
            (None, None) => 0,
        }
    }

    /// The counts after memory management control operation 5, as the picture keeps them for
    /// later pictures to refer to: each less `PicOrderCnt()` of the picture (8.2.1).
    pub fn after_reset(&self) -> Self {
        let temp = self.picture();
        Self {
            top: self.top.map(|t| t.wrapping_sub(temp)),
            bottom: self.bottom.map(|b| b.wrapping_sub(temp)),
        }
    }
}

/// What clause 8.2.1 carries from one picture to the next, for one stream. Give it each
/// picture's first slice header in decoding order.
///
/// Frames left out where `frame_num` has gaps (8.2.5.2) aren't inferred here; the decoded
/// picture buffer that infers them should pass them on through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PicOrderCntState {
    /// `prevPicOrderCntMsb`, of the last reference picture (type 0).
    prev_msb: i64,
    /// `prevPicOrderCntLsb`, likewise.
    prev_lsb: i64,
    /// `FrameNumOffset` of the last picture (types 1 and 2).
    prev_frame_num_offset: i64,
    /// `frame_num` of the last picture.
    prev_frame_num: u32,
}

impl PicOrderCntState {
    /// A state for the start of a stream, which must begin with an IDR picture.
    pub fn new() -> Self {
        Self::default()
    }

    /// The order counts of the picture `slice` starts, under `sps`, the state then moved past
    /// it. A count outside 32 bits is refused and leaves the state as it was.
    pub fn next(&mut self, sps: &Sps, slice: &SliceHeader) -> Result<PicOrderCnt, Error> {
        let counts = match &sps.pic_order_cnt {
            PicOrderCntType::Lsb {
                log2_max_pic_order_cnt_lsb_minus4,
            } => self.lsb_type(*log2_max_pic_order_cnt_lsb_minus4, slice)?,
            PicOrderCntType::Cycle {
                offset_for_non_ref_pic,
                offset_for_top_to_bottom_field,
                offset_for_ref_frame,
                ..
            } => {
                let offset = self.frame_num_offset(sps, slice);
                let cycle = Cycle {
                    non_ref: i64::from(*offset_for_non_ref_pic),
                    top_to_bottom: i64::from(*offset_for_top_to_bottom_field),
                    ref_frames: offset_for_ref_frame,
                };
                self.moved_on(slice, offset, from_cycle(&cycle, offset, slice)?)
            }
            PicOrderCntType::FrameNum => {
                let offset = self.frame_num_offset(sps, slice);
                self.moved_on(slice, offset, from_frame_num(offset, slice)?)
            }
        };
        Ok(counts)
    }

    /// Type 0 (8.2.1.1).
    fn lsb_type(&mut self, log2_minus4: u8, slice: &SliceHeader) -> Result<PicOrderCnt, Error> {
        let max_lsb = 1i64 << (u32::from(log2_minus4) + 4);
        let (prev_msb, prev_lsb) = if slice.idr {
            (0, 0)
        } else {
            (self.prev_msb, self.prev_lsb)
        };
        let lsb = i64::from(slice.pic_order_cnt_lsb);
        let msb = if lsb < prev_lsb && prev_lsb - lsb >= max_lsb / 2 {
            prev_msb + max_lsb
        } else if lsb > prev_lsb && lsb - prev_lsb > max_lsb / 2 {
            prev_msb - max_lsb
        } else {
            prev_msb
        };
        let top = msb + lsb;
        let counts = if !slice.field_pic {
            let bottom = top + i64::from(slice.delta_pic_order_cnt_bottom);
            counted(Some(top), Some(bottom))?
        } else if slice.bottom_field {
            counted(None, Some(top))?
        } else {
            counted(Some(top), None)?
        };
        if slice.nal_ref_idc != 0 {
            (self.prev_msb, self.prev_lsb) = if !slice.resets_counts() {
                (msb, lsb)
            } else if slice.field_pic && slice.bottom_field {
                (0, 0)
            } else {
                (0, i64::from(counts.after_reset().top.unwrap_or(0)))
            };
        }
        Ok(counts)
    }

    /// `FrameNumOffset` (8-6 and 8-11).
    fn frame_num_offset(&self, sps: &Sps, slice: &SliceHeader) -> i64 {
        if slice.idr {
            0
        } else if self.prev_frame_num > slice.frame_num {
            self.prev_frame_num_offset
                .saturating_add(i64::from(sps.max_frame_num()))
        } else {
            self.prev_frame_num_offset
        }
    }

    /// Keeps the frame number and its offset for the next picture, reset by memory management
    /// control operation 5.
    fn moved_on(&mut self, slice: &SliceHeader, offset: i64, counts: PicOrderCnt) -> PicOrderCnt {
        (self.prev_frame_num_offset, self.prev_frame_num) = if slice.resets_counts() {
            (0, 0)
        } else {
            (offset, slice.frame_num)
        };
        counts
    }
}

/// Type 1's offsets from the sequence parameter set.
struct Cycle<'a> {
    non_ref: i64,
    top_to_bottom: i64,
    ref_frames: &'a [i32],
}

/// Type 1 (8.2.1.2), given `FrameNumOffset`.
fn from_cycle(c: &Cycle<'_>, offset: i64, slice: &SliceHeader) -> Result<PicOrderCnt, Error> {
    let too_large = || invalid("a picture order count outside 32 bits");
    let length = i64::try_from(c.ref_frames.len()).unwrap_or(0);
    let mut abs_frame_num = if length != 0 {
        offset.saturating_add(i64::from(slice.frame_num))
    } else {
        0
    };
    if slice.nal_ref_idc == 0 && abs_frame_num > 0 {
        abs_frame_num -= 1;
    }
    let mut expected = 0i64;
    if abs_frame_num > 0 {
        let per_cycle: i64 = c.ref_frames.iter().map(|&o| i64::from(o)).sum();
        let cycles = (abs_frame_num - 1) / length;
        let in_cycle = usize::try_from((abs_frame_num - 1) % length).unwrap_or(0);
        let within: i64 = c
            .ref_frames
            .iter()
            .take(in_cycle + 1)
            .map(|&o| i64::from(o))
            .sum();
        expected = cycles
            .checked_mul(per_cycle)
            .and_then(|e| e.checked_add(within))
            .ok_or_else(too_large)?;
    }
    if slice.nal_ref_idc == 0 {
        expected = expected.saturating_add(c.non_ref);
    }
    let [delta_0, delta_1] = slice.delta_pic_order_cnt.map(i64::from);
    if !slice.field_pic {
        let top = expected.saturating_add(delta_0);
        let bottom = top.saturating_add(c.top_to_bottom).saturating_add(delta_1);
        counted(Some(top), Some(bottom))
    } else if !slice.bottom_field {
        counted(Some(expected.saturating_add(delta_0)), None)
    } else {
        let bottom = expected.saturating_add(c.top_to_bottom);
        counted(None, Some(bottom.saturating_add(delta_0)))
    }
}

/// Type 2 (8.2.1.3), given `FrameNumOffset`.
fn from_frame_num(offset: i64, slice: &SliceHeader) -> Result<PicOrderCnt, Error> {
    let temp = if slice.idr {
        0
    } else {
        let doubled = offset
            .saturating_add(i64::from(slice.frame_num))
            .saturating_mul(2);
        if slice.nal_ref_idc == 0 {
            doubled - 1
        } else {
            doubled
        }
    };
    match (slice.field_pic, slice.bottom_field) {
        (false, _) => counted(Some(temp), Some(temp)),
        (true, false) => counted(Some(temp), None),
        (true, true) => counted(None, Some(temp)),
    }
}

/// Counts that must fit in 32 bits.
fn counted(top: Option<i64>, bottom: Option<i64>) -> Result<PicOrderCnt, Error> {
    let fit = |v: Option<i64>| {
        v.map(|v| i32::try_from(v).map_err(|_| invalid("a picture order count outside 32 bits")))
            .transpose()
    };
    Ok(PicOrderCnt {
        top: fit(top)?,
        bottom: fit(bottom)?,
    })
}

#[cfg(test)]
mod tests;
