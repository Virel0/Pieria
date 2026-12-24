//! The context variables' places and their initial values (ITU-T H.265, 9.3.2.2 and tables
//! 9-4 to 9-31), for the syntax elements of the Main and Main 10 profiles.

use pieria_headers::hevc::SliceType;

/// Where each syntax element's context variables start among a slice segment's.
pub(crate) mod ctx {
    /// `sao_merge_left_flag` and `sao_merge_up_flag`.
    pub(crate) const SAO_MERGE: usize = 0;
    /// `sao_type_idx_luma` and `sao_type_idx_chroma`.
    pub(crate) const SAO_TYPE: usize = 1;
    /// `split_cu_flag`, three.
    pub(crate) const SPLIT_CU: usize = 2;
    /// `cu_transquant_bypass_flag`.
    pub(crate) const BYPASS: usize = 5;
    /// `cu_skip_flag`, three.
    pub(crate) const SKIP: usize = 6;
    /// `pred_mode_flag`.
    pub(crate) const PRED_MODE: usize = 9;
    /// `part_mode`, four.
    pub(crate) const PART_MODE: usize = 10;
    /// `prev_intra_luma_pred_flag`.
    pub(crate) const PREV_INTRA: usize = 14;
    /// `intra_chroma_pred_mode`.
    pub(crate) const INTRA_CHROMA: usize = 15;
    /// `rqt_root_cbf`.
    pub(crate) const RQT_ROOT_CBF: usize = 16;
    /// `merge_flag`.
    pub(crate) const MERGE_FLAG: usize = 17;
    /// `merge_idx`.
    pub(crate) const MERGE_IDX: usize = 18;
    /// `inter_pred_idc`, five.
    pub(crate) const INTER_PRED_IDC: usize = 19;
    /// `ref_idx_l0` and `ref_idx_l1`, two.
    pub(crate) const REF_IDX: usize = 24;
    /// `mvp_l0_flag` and `mvp_l1_flag`.
    pub(crate) const MVP_FLAG: usize = 26;
    /// `split_transform_flag`, three.
    pub(crate) const SPLIT_TRANSFORM: usize = 27;
    /// `cbf_luma`, two.
    pub(crate) const CBF_LUMA: usize = 30;
    /// `cbf_cb` and `cbf_cr`, four.
    pub(crate) const CBF_CHROMA: usize = 32;
    /// `abs_mvd_greater0_flag`.
    pub(crate) const MVD_GREATER0: usize = 36;
    /// `abs_mvd_greater1_flag`.
    pub(crate) const MVD_GREATER1: usize = 37;
    /// `cu_qp_delta_abs`, two.
    pub(crate) const CU_QP_DELTA: usize = 38;
    /// `transform_skip_flag`, luma's then chroma's.
    pub(crate) const TRANSFORM_SKIP: usize = 40;
    /// `last_sig_coeff_x_prefix`, eighteen.
    pub(crate) const LAST_X: usize = 42;
    /// `last_sig_coeff_y_prefix`, eighteen.
    pub(crate) const LAST_Y: usize = 60;
    /// `coded_sub_block_flag`, four.
    pub(crate) const CODED_SUB_BLOCK: usize = 78;
    /// `sig_coeff_flag`, forty-two.
    pub(crate) const SIG: usize = 82;
    /// `coeff_abs_level_greater1_flag`, twenty-four.
    pub(crate) const GREATER1: usize = 124;
    /// `coeff_abs_level_greater2_flag`, six.
    pub(crate) const GREATER2: usize = 148;
}

/// How many context variables there are.
pub(crate) const CONTEXTS: usize = 154;

/// `last_sig_coeff_x_prefix`'s initial values (table 9-26); the y prefix has the same (9-27).
const LAST: [[u8; 18]; 3] = [
    [
        110, 110, 124, 125, 140, 153, 125, 127, 140, 109, 111, 143, 127, 111, 79, 108, 123, 63,
    ],
    [
        125, 110, 94, 110, 95, 79, 125, 111, 110, 78, 110, 111, 111, 95, 94, 108, 123, 108,
    ],
    [
        125, 110, 124, 110, 95, 94, 125, 111, 111, 79, 125, 126, 111, 111, 79, 108, 123, 93,
    ],
];

/// `sig_coeff_flag`'s initial values (table 9-29, ctxIdx 0 to 125).
const SIG: [[u8; 42]; 3] = [
    [
        111, 111, 125, 110, 110, 94, 124, 108, 124, 107, 125, 141, 179, 153, 125, 107, 125, 141,
        179, 153, 125, 107, 125, 141, 179, 153, 125, 140, 139, 182, 182, 152, 136, 152, 136, 153,
        136, 139, 111, 136, 139, 111,
    ],
    [
        155, 154, 139, 153, 139, 123, 123, 63, 153, 166, 183, 140, 136, 153, 154, 166, 183, 140,
        136, 153, 154, 166, 183, 140, 136, 153, 154, 170, 153, 123, 123, 107, 121, 107, 121, 167,
        151, 183, 140, 151, 183, 140,
    ],
    [
        170, 154, 139, 153, 139, 123, 123, 63, 124, 166, 183, 140, 136, 153, 154, 166, 183, 140,
        136, 153, 154, 166, 183, 140, 136, 153, 154, 170, 153, 138, 138, 122, 121, 122, 121, 167,
        151, 183, 140, 151, 183, 140,
    ],
];

/// `coeff_abs_level_greater1_flag`'s initial values (table 9-30).
const GREATER1: [[u8; 24]; 3] = [
    [
        140, 92, 137, 138, 140, 152, 138, 139, 153, 74, 149, 92, 139, 107, 122, 152, 140, 179, 166,
        182, 140, 227, 122, 197,
    ],
    [
        154, 196, 196, 167, 154, 152, 167, 182, 182, 134, 149, 136, 153, 121, 136, 137, 169, 194,
        166, 167, 154, 167, 137, 182,
    ],
    [
        154, 196, 167, 167, 154, 152, 167, 182, 182, 134, 149, 136, 153, 121, 136, 122, 169, 208,
        166, 167, 154, 152, 167, 182,
    ],
];

/// `coeff_abs_level_greater2_flag`'s initial values (table 9-31).
const GREATER2: [[u8; 6]; 3] = [
    [138, 153, 136, 167, 152, 152],
    [107, 167, 91, 122, 107, 167],
    [107, 167, 91, 107, 107, 167],
];

/// The other elements' initial values, as (first context, values for initType 0, 1 and 2). An
/// element I slices don't hold has 154 for initType 0, which nothing reads.
const SMALL: [(usize, [&[u8]; 3]); 23] = [
    (ctx::SAO_MERGE, [&[153], &[153], &[153]]),
    (ctx::SAO_TYPE, [&[200], &[185], &[160]]),
    (
        ctx::SPLIT_CU,
        [&[139, 141, 157], &[107, 139, 126], &[107, 139, 126]],
    ),
    (ctx::BYPASS, [&[154], &[154], &[154]]),
    (ctx::SKIP, [&[154; 3], &[197, 185, 201], &[197, 185, 201]]),
    (ctx::PRED_MODE, [&[154], &[149], &[134]]),
    (
        ctx::PART_MODE,
        [
            &[184, 154, 154, 154],
            &[154, 139, 154, 154],
            &[154, 139, 154, 154],
        ],
    ),
    (ctx::PREV_INTRA, [&[184], &[154], &[183]]),
    (ctx::INTRA_CHROMA, [&[63], &[152], &[152]]),
    (ctx::RQT_ROOT_CBF, [&[154], &[79], &[79]]),
    (ctx::MERGE_FLAG, [&[154], &[110], &[154]]),
    (ctx::MERGE_IDX, [&[154], &[122], &[137]]),
    (
        ctx::INTER_PRED_IDC,
        [&[154; 5], &[95, 79, 63, 31, 31], &[95, 79, 63, 31, 31]],
    ),
    (ctx::REF_IDX, [&[154; 2], &[153, 153], &[153, 153]]),
    (ctx::MVP_FLAG, [&[154], &[168], &[168]]),
    (
        ctx::SPLIT_TRANSFORM,
        [&[153, 138, 138], &[124, 138, 94], &[224, 167, 122]],
    ),
    (ctx::CBF_LUMA, [&[111, 141], &[153, 111], &[153, 111]]),
    (
        ctx::CBF_CHROMA,
        [
            &[94, 138, 182, 154],
            &[149, 107, 167, 154],
            &[149, 92, 167, 154],
        ],
    ),
    (ctx::MVD_GREATER0, [&[154], &[140], &[169]]),
    (ctx::MVD_GREATER1, [&[154], &[198], &[198]]),
    (ctx::CU_QP_DELTA, [&[154; 2], &[154; 2], &[154; 2]]),
    (ctx::TRANSFORM_SKIP, [&[139; 2], &[139; 2], &[139; 2]]),
    (
        ctx::CODED_SUB_BLOCK,
        [
            &[91, 171, 134, 141],
            &[121, 140, 61, 154],
            &[121, 140, 61, 154],
        ],
    ),
];

/// `initType` (9-7).
fn init_type(slice_type: SliceType, cabac_init: bool) -> usize {
    match (slice_type, cabac_init) {
        (SliceType::I, _) => 0,
        (SliceType::P, false) | (SliceType::B, true) => 1,
        (SliceType::P, true) | (SliceType::B, false) => 2,
    }
}

/// A context variable's first state from its `initValue` at `SliceQpY` `qp` (9-4 to 9-6).
fn state(init_value: u8, qp: i32) -> u8 {
    let m = i32::from(init_value >> 4) * 5 - 45;
    let n = (i32::from(init_value & 15) << 3) - 16;
    let pre = (((m * qp.clamp(0, 51)) >> 4) + n).clamp(1, 126);
    let (mps, p) = if pre <= 63 {
        (0, 63 - pre)
    } else {
        (1, pre - 64)
    };
    (p as u8) << 1 | mps
}

/// The context variables as a slice segment of `slice_type` starts with them (9.3.2.2).
pub(crate) fn initial(slice_type: SliceType, cabac_init: bool, qp: i32) -> [u8; CONTEXTS] {
    let t = init_type(slice_type, cabac_init);
    let mut values = [154u8; CONTEXTS];
    let mut put = |at: usize, from: &[u8]| {
        if let Some(to) = values.get_mut(at..at + from.len()) {
            to.copy_from_slice(from);
        }
    };
    for (at, by_type) in &SMALL {
        put(*at, by_type.get(t).copied().unwrap_or_default());
    }
    let pick = |rows: &'static [[u8; 18]; 3]| rows.get(t).map_or(&[][..], |r| &r[..]);
    put(ctx::LAST_X, pick(&LAST));
    put(ctx::LAST_Y, pick(&LAST));
    put(ctx::SIG, SIG.get(t).map_or(&[][..], |r| &r[..]));
    put(ctx::GREATER1, GREATER1.get(t).map_or(&[][..], |r| &r[..]));
    put(ctx::GREATER2, GREATER2.get(t).map_or(&[][..], |r| &r[..]));
    values.map(|v| state(v, qp))
}
