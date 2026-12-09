//! Hand-built parameter sets for the unit tests: a 64x48 picture (4x3 macroblocks) unless
//! said otherwise.

use pieria_core::Limits;

use super::pps::{Pps, parse_picture};
use super::sps::{Sps, parse_sequence};
use crate::test_bits::{nal, se, ue};

/// Fields for [`crate::test_bits::pack`].
pub(crate) type Fields = Vec<(u64, u32)>;

/// Picture order count type 0 with 4 + `log2_minus4` bits of LSBs.
pub(crate) fn poc_type_0(log2_minus4: u64) -> Fields {
    vec![ue(0), ue(log2_minus4)]
}

/// Picture order count type 1 with its offsets.
pub(crate) fn poc_type_1(
    always_zero: bool,
    non_ref: i64,
    top_to_bottom: i64,
    cycle: &[i64],
) -> Fields {
    let mut f = vec![
        ue(1),
        (u64::from(always_zero), 1),
        se(non_ref),
        se(top_to_bottom),
    ];
    f.push(ue(u64::try_from(cycle.len()).unwrap_or(0)));
    f.extend(cycle.iter().map(|&o| se(o)));
    f
}

/// A sequence parameter set's fields: `profile`'s header, the `high` profiles' fields, a
/// frame number of 4 + `log2_frame_num_minus4` bits, the picture order count fields, then a
/// picture of frames only (`interlaced` None) or one that may be fields (Some(MBAFF)).
pub(crate) fn sps_fields(
    profile: u8,
    high: &[(u64, u32)],
    log2_frame_num_minus4: u64,
    poc: &[(u64, u32)],
    interlaced: Option<bool>,
) -> Fields {
    let mut f = vec![(u64::from(profile), 8), (0, 8), (30, 8), ue(0)];
    f.extend(high);
    f.push(ue(log2_frame_num_minus4));
    f.extend(poc);
    f.extend([ue(4), (0, 1), ue(3), ue(2)]);
    match interlaced {
        None => f.push((1, 1)),
        Some(mbaff) => f.extend([(0, 1), (u64::from(mbaff), 1)]),
    }
    f.extend([(1, 1), (0, 1), (0, 1)]); // direct_8x8_inference, no cropping, no VUI
    f
}

/// Reads a sequence parameter set built from `fields`.
pub(crate) fn sps(fields: &[(u64, u32)]) -> Sps {
    parse_sequence(&nal(0x67, fields), &Limits::default()).unwrap_or_else(|e| panic!("{e:?}"))
}

/// A picture parameter set's choices.
#[derive(Default)]
pub(crate) struct PpsSpec {
    pub(crate) cabac: bool,
    pub(crate) bottom_field_pic_order: bool,
    /// The slice group fields; `ue(0)`, one group, when empty.
    pub(crate) groups: Fields,
    pub(crate) l0_minus1: u64,
    pub(crate) l1_minus1: u64,
    pub(crate) weighted_pred: bool,
    pub(crate) weighted_bipred_idc: u64,
    pub(crate) init_qp_minus26: i64,
    pub(crate) deblocking: bool,
    pub(crate) redundant: bool,
    /// The fields after `redundant_pic_cnt_present_flag`, if any.
    pub(crate) tail: Fields,
}

impl PpsSpec {
    /// Its fields, as picture parameter set 0 of sequence parameter set 0.
    pub(crate) fn fields(&self) -> Fields {
        let mut f = vec![ue(0), ue(0), (u64::from(self.cabac), 1)];
        f.push((u64::from(self.bottom_field_pic_order), 1));
        if self.groups.is_empty() {
            f.push(ue(0));
        } else {
            f.extend(&self.groups);
        }
        f.extend([
            ue(self.l0_minus1),
            ue(self.l1_minus1),
            (u64::from(self.weighted_pred), 1),
        ]);
        f.extend([
            (self.weighted_bipred_idc, 2),
            se(self.init_qp_minus26),
            se(0),
            se(0),
        ]);
        f.extend([
            (u64::from(self.deblocking), 1),
            (0, 1),
            (u64::from(self.redundant), 1),
        ]);
        f.extend(&self.tail);
        f
    }

    /// Reads it under `sps`.
    pub(crate) fn read(&self, sps: &Sps) -> Pps {
        parse_picture(&nal(0x68, &self.fields()), sps, &Limits::default())
            .unwrap_or_else(|e| panic!("{e:?}"))
    }
}
