//! Weighted sample prediction (ITU-T H.264, 8.4.2.3): the default average, explicit weights
//! from the slice header, and implicit weights from the pictures' order counts.

use pieria_headers::h264::PredWeightTable;

use crate::sample::Sample;
use crate::slice::RefPic;

/// The weights and offset applied to one or two predictions: `log_wd` is `logWD`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Weight {
    pub(crate) log_wd: u32,
    pub(crate) w: [i32; 2],
    pub(crate) o: [i32; 2],
}

impl Weight {
    /// The weighting for samples `S`: the offsets are in units of 8 bits (8.4.2.3:
    /// `o = offset * (1 << (BitDepth - 8))`).
    #[inline(always)]
    pub(crate) fn at_depth<S: Sample>(self) -> Self {
        Self {
            o: self.o.map(|o| o << S::UP),
            ..self
        }
    }
}

/// How a slice weights its predictions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Weights {
    /// The default: one prediction as it is, two averaged.
    Default,
    /// Explicit weights (`weighted_pred_flag` in P slices, `weighted_bipred_idc` 1 in B).
    Explicit(PredWeightTable),
    /// Implicit weights for bi-prediction (`weighted_bipred_idc` 2).
    Implicit,
}

/// `DistScaleFactor` (8-197 to 8-201) of a picture at `poc` between `pic0` and `pic1`, or None
/// where their order counts are the same.
pub(crate) fn dist_scale_factor(poc: i32, poc0: i32, poc1: i32) -> Option<i32> {
    let tb = poc.saturating_sub(poc0).clamp(-128, 127);
    let td = poc1.saturating_sub(poc0).clamp(-128, 127);
    if td == 0 {
        return None;
    }
    let tx = (16384 + (td / 2).abs()) / td;
    Some(((tb * tx + 32) >> 6).clamp(-1024, 1023))
}

impl Weights {
    /// The weights of plane `plane` (0 luma, 1 Cb, 2 Cr) for a block predicted from reference
    /// `r[0]` of list 0 and `r[1]` of list 1 (−1 for a list not used), at `poc`, or None for the
    /// default.
    pub(crate) fn of(
        &self,
        plane: usize,
        r: [i8; 2],
        refs: [Option<&RefPic<'_>>; 2],
        poc: i32,
    ) -> Option<Weight> {
        match self {
            Self::Default => None,
            Self::Implicit => {
                let [Some(p0), Some(p1)] = refs else {
                    return None;
                };
                let (w0, w1) = implicit(poc, p0, p1);
                Some(Weight {
                    log_wd: 5,
                    w: [w0, w1],
                    o: [0, 0],
                })
            }
            Self::Explicit(table) => Some(explicit(table, plane, r)),
        }
    }
}

/// Implicit weights (8.4.2.3.1): 32 each where the pictures' distances don't give them.
fn implicit(poc: i32, p0: &RefPic<'_>, p1: &RefPic<'_>) -> (i32, i32) {
    if p0.long_term || p1.long_term {
        return (32, 32);
    }
    match dist_scale_factor(poc, p0.poc, p1.poc) {
        Some(dsf) if (-64..=128).contains(&(dsf >> 2)) => (64 - (dsf >> 2), dsf >> 2),
        _ => (32, 32),
    }
}

/// Explicit weights of `table` for plane `plane` and references `r`.
fn explicit(table: &PredWeightTable, plane: usize, r: [i8; 2]) -> Weight {
    let log_wd = u32::from(if plane == 0 {
        table.luma_log2_weight_denom
    } else {
        table.chroma_log2_weight_denom
    });
    let mut w = [1 << log_wd; 2];
    let mut o = [0; 2];
    for (list, entries) in [&table.l0, &table.l1].into_iter().enumerate() {
        let Some(entry) = usize::try_from(r.get(list).copied().unwrap_or(-1))
            .ok()
            .and_then(|i| entries.get(i))
        else {
            continue;
        };
        let pair = if plane == 0 {
            entry.luma
        } else {
            entry.chroma.and_then(|c| c.get(plane - 1).copied())
        };
        if let (Some((weight, offset)), Some(wl), Some(ol)) =
            (pair, w.get_mut(list), o.get_mut(list))
        {
            *wl = i32::from(weight);
            *ol = i32::from(offset);
        }
    }
    Weight { log_wd, w, o }
}

/// One prediction weighted (8-271 and 8-272).
#[inline]
pub(crate) fn one<S: Sample>(p: S, w: i32, o: i32, log_wd: u32) -> S {
    let p = p.int();
    let v = if log_wd >= 1 {
        ((p * w + (1 << (log_wd - 1))) >> log_wd) + o
    } else {
        p * w + o
    };
    S::clip(v)
}

/// Two predictions weighted (8-273).
#[inline]
pub(crate) fn two<S: Sample>(p0: S, p1: S, wt: &Weight) -> S {
    let [w0, w1] = wt.w;
    let [o0, o1] = wt.o;
    let v = ((p0.int() * w0 + p1.int() * w1 + (1 << wt.log_wd)) >> (wt.log_wd + 1))
        + ((o0 + o1 + 1) >> 1);
    S::clip(v)
}

#[cfg(test)]
mod tests;
