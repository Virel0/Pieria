//! A channel pair's joint coding: mid and side (M/S), and intensity bands, which take the left
//! channel's lines at a level and sign (`docs/observations/aac-decoding.md`).

use crate::ics::{Channel, INTENSITY_IN, INTENSITY_OUT, MAX_BANDS, NOISE, Rate};

/// Which bands of a channel pair use M/S, by group: the frame's mask field and its flags.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MidSide {
    pub(crate) flags: [[bool; MAX_BANDS]; 8],
}

impl Default for MidSide {
    fn default() -> Self {
        Self {
            flags: [[false; MAX_BANDS]; 8],
        }
    }
}

/// Applies M/S and intensity bands to a pair whose spectra are decoded. A band coded M/S, where
/// neither channel is noise or intensity, becomes left = M + S and right = M - S. An intensity
/// band of the right channel is the left's lines times 2^(-position / 4), negated for book 14,
/// and negated again where the band's M/S flag is set. Both need the pair's common window.
pub(crate) fn joint(left: &mut Channel, right: &mut Channel, ms: &MidSide, rate: &Rate) {
    joint_inlined(left, right, ms, rate);
}

/// [`joint`] inlined into its caller, for `crate::simd`'s copy for AVX2.
#[inline(always)]
pub(crate) fn joint_inlined(left: &mut Channel, right: &mut Channel, ms: &MidSide, rate: &Rate) {
    let info = left.info;
    // Without a common window the bands don't line up; neither encoder wrote intensity there,
    // and it wasn't measured, so such bands stay silent.
    if right.info != info {
        return;
    }
    let edges = info.bands(rate);
    let stride = if info.short() { 128 } else { 0 };
    let mut window = 0;
    for g in 0..info.group_count {
        let size = usize::from(info.groups.get(g).copied().unwrap_or(0));
        let (Some(lb), Some(rb), Some(rv), Some(flags)) = (
            left.books.get(g),
            right.books.get(g),
            right.values.get(g),
            ms.flags.get(g),
        ) else {
            continue;
        };
        for band in 0..info.max_sfb {
            let (Some(&lo), Some(&hi)) = (edges.get(band), edges.get(band + 1)) else {
                continue;
            };
            let l_book = lb.get(band).copied().unwrap_or(0);
            let r_book = rb.get(band).copied().unwrap_or(0);
            let flag = flags.get(band).copied().unwrap_or(false);
            let intensity = matches!(r_book, INTENSITY_OUT | INTENSITY_IN);
            let scale = if intensity {
                let level = 2f32.powf(-(rv.get(band).copied().unwrap_or(0) as f32) / 4.0);
                let negative = (r_book == INTENSITY_OUT) != flag;
                if negative { -level } else { level }
            } else {
                0.0
            };
            for w in window..window + size {
                let range = w * stride + usize::from(lo)..w * stride + usize::from(hi);
                let (Some(l), Some(r)) = (
                    left.spectrum.get_mut(range.clone()),
                    right.spectrum.get_mut(range),
                ) else {
                    continue;
                };
                if intensity {
                    for (r, &l) in r.iter_mut().zip(l.iter()) {
                        *r = l * scale;
                    }
                } else if flag && l_book != NOISE && r_book != NOISE {
                    for (l, r) in l.iter_mut().zip(r.iter_mut()) {
                        (*l, *r) = (*l + *r, *l - *r);
                    }
                }
            }
        }
        window += size;
    }
}
