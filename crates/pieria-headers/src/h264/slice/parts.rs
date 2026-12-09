//! The variable-length parts of a slice header: reference picture list modification (7.3.3.1),
//! the prediction weight table (7.3.3.2) and decoded reference picture marking (7.3.3.3).

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

use crate::h264::sps::{ranged, signed};
use crate::{invalid, small};

/// One step of a reference picture list modification (`modification_of_pic_nums_idc` and the
/// value after it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListModification {
    /// Idc 0: the short-term picture `abs_diff_pic_num_minus1` + 1 below the prediction.
    Subtract(u32),
    /// Idc 1: the short-term picture `abs_diff_pic_num_minus1` + 1 above the prediction.
    Add(u32),
    /// Idc 2: the long-term picture `long_term_pic_num`.
    LongTerm(u32),
}

/// The prediction weight table (7.3.3.2), for explicit weighted prediction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PredWeightTable {
    /// `luma_log2_weight_denom`, 0 to 7.
    pub luma_log2_weight_denom: u8,
    /// `chroma_log2_weight_denom`, 0 to 7; 0 when there is no chroma.
    pub chroma_log2_weight_denom: u8,
    /// One entry per active reference in list 0.
    pub l0: Vec<PredWeight>,
    /// One entry per active reference in list 1: empty but in B slices.
    pub l1: Vec<PredWeight>,
}

/// One reference picture's weights. Where a flag is clear, the weight is the default,
/// 2^denominator, and the offset 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PredWeight {
    /// `luma_weight_lX` and `luma_offset_lX`, −128 to 127, if `luma_weight_lX_flag` is set.
    pub luma: Option<(i8, i8)>,
    /// `chroma_weight_lX` and `chroma_offset_lX` for Cb then Cr, if `chroma_weight_lX_flag` is
    /// set.
    pub chroma: Option<[(i8, i8); 2]>,
}

/// Decoded reference picture marking (7.3.3.3), in slices of reference pictures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefPicMarking {
    /// An IDR picture's two flags.
    Idr {
        /// `no_output_of_prior_pics_flag`.
        no_output_of_prior_pics: bool,
        /// `long_term_reference_flag`: the picture is marked long-term.
        long_term_reference: bool,
    },
    /// `adaptive_ref_pic_marking_mode_flag` clear: the sliding window.
    SlidingWindow,
    /// The memory management control operations, the ending 0 left out.
    Adaptive(Vec<Mmco>),
}

/// A memory management control operation (`memory_management_control_operation` 1 to 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mmco {
    /// 1: unmark a short-term picture, `difference_of_pic_nums_minus1` + 1 below this one.
    UnmarkShortTerm(u32),
    /// 2: unmark the long-term picture `long_term_pic_num`.
    UnmarkLongTerm(u32),
    /// 3: make a short-term picture (`difference_of_pic_nums_minus1`) long-term, at
    /// `long_term_frame_idx`.
    ShortTermToLongTerm(u32, u32),
    /// 4: set `max_long_term_frame_idx_plus1`.
    MaxLongTermFrameIdx(u32),
    /// 5: unmark every reference picture, and start counting frames and picture order anew.
    UnmarkAll,
    /// 6: mark this picture long-term, at `long_term_frame_idx`.
    CurrentToLongTerm(u32),
}

/// One list's `ref_pic_list_modification_flag_lX` and steps. At most `active` steps, the
/// list's active references, may come before the ending idc 3; each difference must be below `max_pic_num`.
pub(crate) fn modifications(
    r: &mut BitReader<'_>,
    active: u32,
    max_pic_num: u32,
) -> Result<(bool, Vec<ListModification>), Error> {
    if !r.read_bit()? {
        return Ok((false, Vec::new()));
    }
    let mut steps = Vec::new();
    loop {
        let idc = r.read_ue()?;
        if idc == 3 {
            return Ok((true, steps));
        }
        if steps.len() >= usize::try_from(active).unwrap_or(usize::MAX) {
            return Err(invalid("more list modifications than references"));
        }
        let value = small(r.read_ue()?)?;
        steps.push(match idc {
            0 | 1 if value >= max_pic_num => {
                return Err(invalid("a picture number difference past the largest"));
            }
            0 => ListModification::Subtract(value),
            1 => ListModification::Add(value),
            2 => ListModification::LongTerm(value),
            _ => return Err(invalid("a list modification other than 0 to 3")),
        });
    }
}

/// The prediction weight table: `l1_active` is 0 but in B slices, and `chroma` says whether
/// `ChromaArrayType` isn't 0.
pub(crate) fn pred_weight_table(
    r: &mut BitReader<'_>,
    l0_active: u32,
    l1_active: u32,
    chroma: bool,
) -> Result<PredWeightTable, Error> {
    let luma_log2_weight_denom = ranged(r.read_ue()?, 7, "a weight denominator past 2^7")?;
    let chroma_log2_weight_denom = if chroma {
        ranged(r.read_ue()?, 7, "a weight denominator past 2^7")?
    } else {
        0
    };
    let mut lists = [Vec::new(), Vec::new()];
    for (list, active) in lists.iter_mut().zip([l0_active, l1_active]) {
        for _ in 0..active {
            let luma = if r.read_bit()? {
                Some((weight(r)?, weight(r)?))
            } else {
                None
            };
            let chroma = if chroma && r.read_bit()? {
                Some([(weight(r)?, weight(r)?), (weight(r)?, weight(r)?)])
            } else {
                None
            };
            list.push(PredWeight { luma, chroma });
        }
    }
    let [l0, l1] = lists;
    Ok(PredWeightTable {
        luma_log2_weight_denom,
        chroma_log2_weight_denom,
        l0,
        l1,
    })
}

/// A weight or offset, −128 to 127.
fn weight(r: &mut BitReader<'_>) -> Result<i8, Error> {
    i8::try_from(r.read_se()?).map_err(|_| invalid("a weight or offset outside -128 to 127"))
}

/// Decoded reference picture marking, for an IDR picture or not. The operations are held
/// within `limits`.
pub(crate) fn marking(
    r: &mut BitReader<'_>,
    idr: bool,
    limits: &Limits,
) -> Result<RefPicMarking, Error> {
    if idr {
        return Ok(RefPicMarking::Idr {
            no_output_of_prior_pics: r.read_bit()?,
            long_term_reference: r.read_bit()?,
        });
    }
    if !r.read_bit()? {
        return Ok(RefPicMarking::SlidingWindow);
    }
    let mut operations = Vec::new();
    loop {
        let op = r.read_ue()?;
        let mut value = || small(r.read_ue()?);
        operations.push(match op {
            0 => return Ok(RefPicMarking::Adaptive(operations)),
            1 => Mmco::UnmarkShortTerm(value()?),
            2 => Mmco::UnmarkLongTerm(value()?),
            3 => Mmco::ShortTermToLongTerm(value()?, value()?),
            4 => Mmco::MaxLongTermFrameIdx(value()?),
            5 => Mmco::UnmarkAll,
            6 => Mmco::CurrentToLongTerm(value()?),
            _ => return Err(invalid("a memory management operation past 6")),
        });
        let count = u64::try_from(operations.len()).unwrap_or(u64::MAX);
        limits.elements(count, r.position() / 8)?;
    }
}

/// A signed 32-bit picture order count delta.
pub(crate) fn delta(r: &mut BitReader<'_>) -> Result<i32, Error> {
    signed(r.read_se()?)
}
