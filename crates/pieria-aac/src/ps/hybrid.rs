//! Parametric stereo's hybrid bands, as `docs/observations/aac-ps-hybrid.md` measured them: the
//! lowest QMF subbands are each split into hybrid bands by filters of 13 slots, turned from a
//! prototype, so the parameter bands can meet inside a subband; every other subband stays
//! whole. Each hybrid band and each whole subband follows one parameter band. Joining the
//! hybrid bands back is summing a subband's own.
//!
//! The filters reach 6 slots either side, so a frame's hybrid bands need its split subbands
//! from 6 slots before it to 6 slots after it. Those after are the next frame's first, which
//! the core's lookahead holds.

use crate::sbr::qmf::Complex;
use crate::tables::{
    PS_HYBRID_BANDS_10, PS_HYBRID_BANDS_20, PS_HYBRID_BANDS_34, PS_HYBRID_P8_TAP_4,
    PS_HYBRID_PROTOTYPES, PS_HYBRID_SPLIT_20, PS_HYBRID_SPLIT_34, PS_SUBBAND_BANDS_10,
    PS_SUBBAND_BANDS_20, PS_SUBBAND_BANDS_34,
};

/// The slots a filter reaches on either side of the one it makes.
pub const REACH: usize = 6;
/// Taps in a hybrid filter.
const TAPS: usize = 2 * REACH + 1;
/// The 8-band prototype's place in `PS_HYBRID_PROTOTYPES`: its tap 4 cancels in IID alone and
/// was measured with decorrelation (`PS_HYBRID_P8_TAP_4`).
const P8: usize = 2;
/// The most subbands a split takes: 5, in the 34-band setups.
pub const MAX_SPLIT: usize = 5;
/// The most hybrid bands a split makes: 32, in the 34-band setups.
pub const MAX_HYBRID: usize = 32;

/// The two ways of splitting: one shared by the 10- and 20-band setups, one for 34 bands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    /// Subbands 0 to 2 into 8, 2 and 2 hybrid bands.
    Twenty,
    /// Subbands 0 to 4 into 12, 8, 4, 4 and 4 hybrid bands.
    ThirtyFour,
}

impl Split {
    /// The split for IID and ICC in `bands` bands: 10 and 20 share one.
    pub fn for_bands(bands: usize) -> Self {
        if bands == 34 {
            Self::ThirtyFour
        } else {
            Self::Twenty
        }
    }

    fn table(self) -> &'static [(u8, u8, u8, bool)] {
        match self {
            Self::Twenty => &PS_HYBRID_SPLIT_20,
            Self::ThirtyFour => &PS_HYBRID_SPLIT_34,
        }
    }

    /// How many subbands it splits: 3 or 5.
    pub fn subbands(self) -> usize {
        self.table().len()
    }

    /// How many hybrid bands it makes: 12 or 32.
    pub fn hybrid_bands(self) -> usize {
        self.table()
            .iter()
            .map(|&(_, q, _, _)| usize::from(q))
            .sum()
    }

    /// The subband hybrid band `j` is split from.
    pub fn subband_of(self, j: usize) -> usize {
        let mut end = 0;
        for &(k, q, _, _) in self.table() {
            end += usize::from(q);
            if j < end {
                return usize::from(k);
            }
        }
        0
    }
}

/// The parameter band hybrid band `j` follows when IID and ICC have `bands` bands (10, 20 or
/// 34).
pub fn hybrid_band(bands: usize, j: usize) -> usize {
    let table: &[u8] = match bands {
        10 => &PS_HYBRID_BANDS_10,
        20 => &PS_HYBRID_BANDS_20,
        _ => &PS_HYBRID_BANDS_34,
    };
    table.get(j).map_or(0, |&b| usize::from(b))
}

/// The parameter band subband `k`, above the split, follows when IID and ICC have `bands`
/// bands.
pub fn subband_band(bands: usize, k: usize) -> usize {
    let (table, first): (&[u8], usize) = match bands {
        10 => (&PS_SUBBAND_BANDS_10, 3),
        20 => (&PS_SUBBAND_BANDS_20, 3),
        _ => (&PS_SUBBAND_BANDS_34, 5),
    };
    k.checked_sub(first)
        .and_then(|i| table.get(i))
        .map_or(0, |&b| usize::from(b))
}

/// The hybrid bands' filters for one split.
#[derive(Debug, Clone)]
pub struct Hybrid {
    split: Split,
    /// Each hybrid band's subband and its taps, for slot offsets 6 down to -6: tap n weighs
    /// the subband `REACH - n` slots before the slot made.
    filters: [(usize, [Complex; TAPS]); MAX_HYBRID],
    /// The same taps a list per tap: each tap's real parts for every band, then its imaginary
    /// parts, for the compiler to run the bands side by side.
    taps: [[[f32; MAX_HYBRID]; 2]; TAPS],
}

impl Hybrid {
    /// The filters of `split`.
    pub fn new(split: Split) -> Self {
        let mut filters = [(0, [Complex::default(); TAPS]); MAX_HYBRID];
        let mut slots = filters.iter_mut();
        for &(k, count, proto, complex) in split.table() {
            let mut prototype = PS_HYBRID_PROTOTYPES
                .get(usize::from(proto))
                .copied()
                .unwrap_or_default();
            if usize::from(proto) == P8
                && let Some(t) = prototype.get_mut(4)
            {
                *t = PS_HYBRID_P8_TAP_4;
            }
            for q in 0..usize::from(count) {
                let Some((subband, taps)) = slots.next() else {
                    break;
                };
                *subband = usize::from(k);
                for (n, tap) in taps.iter_mut().enumerate() {
                    let d = REACH as f64 - n as f64;
                    let g = prototype
                        .get(n.abs_diff(REACH))
                        .copied()
                        .unwrap_or_default();
                    let turn = if complex {
                        std::f64::consts::PI * (2 * q + 1) as f64 * d / f64::from(count)
                    } else {
                        std::f64::consts::PI * q as f64 * d
                    };
                    let (sin, cos) = if complex {
                        turn.sin_cos()
                    } else {
                        (0.0, turn.cos())
                    };
                    *tap = Complex {
                        re: (g * cos) as f32,
                        im: (g * sin) as f32,
                    };
                }
            }
        }
        let mut taps = [[[0.0; MAX_HYBRID]; 2]; TAPS];
        for (j, (_, filter)) in filters.iter().enumerate() {
            for ([re, im], tap) in taps.iter_mut().zip(filter) {
                if let (Some(r), Some(i)) = (re.get_mut(j), im.get_mut(j)) {
                    (*r, *i) = (tap.re, tap.im);
                }
            }
        }
        Self {
            split,
            filters,
            taps,
        }
    }

    /// The split these filters make.
    pub fn split(&self) -> Split {
        self.split
    }

    /// Splits slots into hybrid bands: `low` holds the split subbands for `out.len()` slots and
    /// `REACH` more on either side; `out` gets each slot's hybrid bands, in the split's order.
    #[inline(always)]
    pub fn analysis(&self, low: &[[Complex; MAX_SPLIT]], out: &mut [[Complex; MAX_HYBRID]]) {
        match self.split {
            Split::Twenty => self.analysis_lanes::<16>(low, out),
            Split::ThirtyFour => self.analysis_lanes::<MAX_HYBRID>(low, out),
        }
    }

    /// [`Hybrid::analysis`] with the bands in `N` lanes, at least the split's: each band's sum
    /// adds its taps' terms in order, as one band alone would.
    #[inline(always)]
    fn analysis_lanes<const N: usize>(
        &self,
        low: &[[Complex; MAX_SPLIT]],
        out: &mut [[Complex; MAX_HYBRID]],
    ) {
        let n = self.split.hybrid_bands();
        let mut taps = [[[0.0f32; N]; 2]; TAPS];
        for (to, from) in taps.iter_mut().flatten().zip(self.taps.iter().flatten()) {
            if let Some(from) = from.first_chunk::<N>() {
                *to = *from;
            }
        }
        // The last `TAPS` slots' values of each band's subband, the oldest at `made % TAPS`.
        let mut ring = [[[0.0f32; N]; 2]; TAPS];
        for (i, row) in low.iter().enumerate() {
            if let Some([re, im]) = ring.get_mut(i % TAPS) {
                let lanes = re.iter_mut().zip(im.iter_mut());
                for ((r, m), (k, _)) in lanes.zip(&self.filters) {
                    let x = row.get(*k).copied().unwrap_or_default();
                    (*r, *m) = (x.re, x.im);
                }
            }
            let Some(made) = (i + 1).checked_sub(TAPS) else {
                continue;
            };
            let Some(slot) = out.get_mut(made) else {
                break;
            };
            let mut acc = [[0.0f32; N]; 2];
            let window = ring.iter().cycle().skip(made % TAPS);
            for ([tr, ti], [xr, xi]) in taps.iter().zip(window) {
                let [ar, ai] = &mut acc;
                let lanes = ar.iter_mut().zip(ai.iter_mut());
                let values = tr.iter().zip(ti).zip(xr.iter().zip(xi));
                for ((ar, ai), ((tr, ti), (xr, xi))) in lanes.zip(values) {
                    *ar += tr * xr - ti * xi;
                    *ai += tr * xi + ti * xr;
                }
            }
            let [ar, ai] = acc;
            for (band, (re, im)) in slot.iter_mut().zip(ar.into_iter().zip(ai)).take(n) {
                *band = Complex { re, im };
            }
        }
    }

    /// Joins one slot's hybrid bands back into the split subbands: each subband the sum of its
    /// own.
    #[inline(always)]
    pub fn synthesis(&self, hybrid: &[Complex; MAX_HYBRID]) -> [Complex; MAX_SPLIT] {
        let mut out = [Complex::default(); MAX_SPLIT];
        for (band, (k, _)) in hybrid
            .iter()
            .zip(&self.filters)
            .take(self.split.hybrid_bands())
        {
            if let Some(o) = out.get_mut(*k) {
                o.re += band.re;
                o.im += band.im;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
