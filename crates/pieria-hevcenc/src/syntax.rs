//! A coding unit as bins (ITU-T H.265, 7.3.8.5 to 7.3.8.12), for the stream or for counting
//! what it would take there.

use crate::cabac::Bins;
use crate::cu::{Cu, Mv, Pred};
use crate::params::Kind;
use crate::tables::contexts::ctx;

pub(crate) mod residual;

use residual::{Block, residual};

/// What a slice's coding units share.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Env {
    /// The slice's kind.
    pub(crate) kind: Kind,
    /// The coding tree blocks' size.
    pub(crate) ctu_log2: u32,
    /// `MaxNumMergeCand`.
    pub(crate) merge_most: u8,
    /// Whether signs are hidden.
    pub(crate) hide: bool,
}

/// What a coding unit's bins depend on beside itself.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Near {
    /// How many of the units to the left and above were skipped.
    pub(crate) skips: usize,
    /// The three likeliest intra modes (8.4.2).
    pub(crate) likely: [u8; 3],
}

/// A coding unit's levels: each transform unit's line by line, luma's units 1024 levels apart
/// and chroma's 256 where there are four, in the order they are coded.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Levels<'a> {
    /// Luma's.
    pub(crate) y: &'a [i16],
    /// Cb's and Cr's.
    pub(crate) c: [&'a [i16]; 2],
}

/// `split_cu_flag` (7.3.8.4) of a block, `deeper` of whose neighbours to the left and above are
/// split further than it.
pub(crate) fn split<B: Bins>(b: &mut B, deeper: usize, flag: bool) {
    b.decision(ctx::SPLIT_CU + deeper, flag);
}

/// `end_of_slice_segment_flag` aside, everything of `cu`.
pub(crate) fn unit<B: Bins>(b: &mut B, env: &Env, near: &Near, cu: &Cu, levels: &Levels<'_>) {
    if env.kind != Kind::I {
        let skip = matches!(cu.pred, Pred::Skip { .. });
        b.decision(ctx::SKIP + near.skips, skip);
        if let Pred::Skip { index } = cu.pred {
            merge_index(b, env, index);
            return;
        }
        b.decision(ctx::PRED_MODE, matches!(cu.pred, Pred::Intra { .. }));
    }
    match cu.pred {
        Pred::Intra { luma, chroma } => {
            if cu.log2 == 3 {
                b.decision(ctx::PART_MODE, true);
            }
            intra_modes(b, near, luma, chroma);
        }
        Pred::Skip { index } | Pred::Merge { index } => {
            b.decision(ctx::PART_MODE, true);
            b.decision(ctx::MERGE_FLAG, true);
            merge_index(b, env, index);
        }
        Pred::Inter { lists, mvd, mvp } => {
            b.decision(ctx::PART_MODE, true);
            b.decision(ctx::MERGE_FLAG, false);
            if env.kind == Kind::B {
                let depth = (env.ctu_log2 - u32::from(cu.log2)) as usize;
                b.decision(ctx::INTER_PRED_IDC + depth, lists == 3);
                if lists != 3 {
                    b.decision(ctx::INTER_PRED_IDC + 4, lists == 2);
                }
            }
            for (list, (d, p)) in mvd.iter().zip(mvp).enumerate() {
                if lists >> list & 1 != 0 {
                    vector_difference(b, *d);
                    b.decision(ctx::MVP_FLAG, p != 0);
                }
            }
            let coded = cu.cbf != [0; 3];
            b.decision(ctx::RQT_ROOT_CBF, coded);
            if !coded {
                return;
            }
        }
    }
    transform_tree(b, env, cu, levels);
}

/// `merge_idx`.
fn merge_index<B: Bins>(b: &mut B, env: &Env, index: u8) {
    let most = env.merge_most.saturating_sub(1);
    if most == 0 {
        return;
    }
    b.decision(ctx::MERGE_IDX, index > 0);
    for i in 1..most {
        if index < i {
            break;
        }
        b.bypass(index > i);
    }
}

/// `prev_intra_luma_pred_flag`, `mpm_idx` or `rem_intra_luma_pred_mode`, and
/// `intra_chroma_pred_mode`, for luma mode `luma` and chroma's choice `chroma` of 0 to 4.
fn intra_modes<B: Bins>(b: &mut B, near: &Near, luma: u8, chroma: u8) {
    let place = near.likely.iter().position(|&m| m == luma);
    b.decision(ctx::PREV_INTRA, place.is_some());
    match place {
        Some(0) => b.bypass(false),
        Some(i) => b.bypass_bits(if i == 1 { 2 } else { 3 }, 2),
        None => {
            let below = near.likely.iter().filter(|&&m| m < luma).count();
            b.bypass_bits(u32::from(luma) - below as u32, 5);
        }
    }
    b.decision(ctx::INTRA_CHROMA, chroma != 4);
    if chroma != 4 {
        b.bypass_bits(u32::from(chroma), 2);
    }
}

/// `mvd_coding( )` (7.3.8.9).
fn vector_difference<B: Bins>(b: &mut B, mvd: Mv) {
    let abs = mvd.map(i16::unsigned_abs);
    for a in abs {
        b.decision(ctx::MVD_GREATER0, a > 0);
    }
    for a in abs {
        if a > 0 {
            b.decision(ctx::MVD_GREATER1, a > 1);
        }
    }
    for (a, d) in abs.into_iter().zip(mvd) {
        if a > 1 {
            exp_golomb_1(b, u32::from(a) - 2);
        }
        if a > 0 {
            b.bypass(d < 0);
        }
    }
}

/// The Exp-Golomb binarisation of order 1 (9.3.3.5).
fn exp_golomb_1<B: Bins>(b: &mut B, mut value: u32) {
    let mut k = 1;
    while value >= 1 << k {
        b.bypass(true);
        value -= 1 << k;
        k += 1;
    }
    b.bypass(false);
    b.bypass_bits(value, k);
}

/// `transform_tree( )` (7.3.8.8) with no more splits than sizes force: a unit of 64 holds four
/// transform units, and others one.
fn transform_tree<B: Bins>(b: &mut B, env: &Env, cu: &Cu, levels: &Levels<'_>) {
    let intra = matches!(cu.pred, Pred::Intra { .. });
    let [y, cb, cr] = cu.cbf;
    b.decision(ctx::CBF_CHROMA, cb != 0);
    b.decision(ctx::CBF_CHROMA, cr != 0);
    let log2 = u32::from(cu.log2);
    let mut delta = cu.delta;
    if log2 <= 5 {
        if intra || cb != 0 || cr != 0 {
            b.decision(ctx::CBF_LUMA + 1, y != 0);
        }
        if [y, cb, cr] != [0; 3] {
            quantiser_delta(b, &mut delta);
        }
        transform_unit(b, env, cu, [y, cb, cr].map(|c| c != 0), (log2, 0), levels);
        return;
    }
    for unit in 0..4 {
        let has = [y, cb, cr].map(|c| c >> unit & 1 != 0);
        if cb != 0 {
            b.decision(ctx::CBF_CHROMA + 1, has[1]);
        }
        if cr != 0 {
            b.decision(ctx::CBF_CHROMA + 1, has[2]);
        }
        b.decision(ctx::CBF_LUMA, has[0]);
        if has != [false; 3] {
            quantiser_delta(b, &mut delta);
        }
        transform_unit(b, env, cu, has, (5, unit), levels);
    }
}

/// `cu_qp_delta_abs` and `cu_qp_delta_sign_flag` (7.3.8.14, 9.3.3.10), once, if `delta` holds one:
/// before the levels of the first transform unit of a coding tree block that has any.
fn quantiser_delta<B: Bins>(b: &mut B, delta: &mut Option<i8>) {
    let Some(delta) = delta.take() else {
        return;
    };
    let size = u32::from(delta.unsigned_abs());
    for bin in 0..size.min(5) {
        b.decision(ctx::CU_QP_DELTA + usize::from(bin > 0), true);
    }
    if size < 5 {
        b.decision(ctx::CU_QP_DELTA + usize::from(size > 0), false);
    } else {
        // The rest as an Exp-Golomb code of order 0.
        let (mut rest, mut k) = (size - 5, 0);
        while rest >= 1 << k {
            b.bypass(true);
            rest -= 1 << k;
            k += 1;
        }
        b.bypass(false);
        b.bypass_bits(rest, k);
    }
    if size > 0 {
        b.bypass(delta < 0);
    }
}

/// `transform_unit( )` (7.3.8.10): transform unit `unit` of `cu`, `1 << log2` across, whose
/// planes `has` hold levels.
fn transform_unit<B: Bins>(
    b: &mut B,
    env: &Env,
    cu: &Cu,
    has: [bool; 3],
    (log2, unit): (u32, usize),
    levels: &Levels<'_>,
) {
    let (luma, chroma) = match cu.pred {
        Pred::Intra { luma, chroma } => (Some(luma), Some(crate::intra::chroma_mode(luma, chroma))),
        _ => (None, None),
    };
    if has[0] {
        let block = Block {
            levels: levels.y.get(unit * 1024..).unwrap_or_default(),
            log2,
            chroma: false,
            scan: scan_of(luma.filter(|_| log2 == 3)),
            hide: env.hide,
        };
        residual(b, &block);
    }
    for (c, levels) in levels.c.iter().enumerate() {
        if has.get(c + 1) == Some(&true) {
            let block = Block {
                levels: levels.get(unit * 256..).unwrap_or_default(),
                log2: log2 - 1,
                chroma: true,
                scan: scan_of(chroma.filter(|_| log2 == 3)),
                hide: env.hide,
            };
            residual(b, &block);
        }
    }
}

/// `scanIdx` (7.4.9.11) of an intra block of 4x4, or of luma's of 8x8, of prediction mode
/// `mode`; of any other, with none.
pub(crate) fn scan_of(mode: Option<u8>) -> usize {
    match mode {
        Some(6..=14) => 2,
        Some(22..=30) => 1,
        _ => 0,
    }
}
