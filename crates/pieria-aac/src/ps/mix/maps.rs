//! Where a frame's values sit on the grid the mixing runs on, and how mixes move between the
//! grids, as `docs/observations/aac-ps-mix.md` measured them.

use super::{Mix, ZERO_MIX};
use crate::ps::{Frame, Header, MAX_BANDS, MAX_PHASE_BANDS};
use crate::sbr::qmf::Complex;
use crate::tables::{PS_MIX_TO_20, PS_MIX_TO_34};

/// The smaller grid: 10-band values sit on it by halves.
pub(super) const TWENTY: usize = 20;
/// The larger grid.
pub(super) const THIRTY_FOUR: usize = 34;

/// The grid a header's values mix on: 34 bands when IID or ICC, coded, has 34, else 20.
pub(super) fn grid(header: &Header) -> usize {
    let is34 = |m: Option<u8>| m.is_some_and(|m| m % 3 == 2);
    if is34(header.iid) || is34(header.icc) {
        THIRTY_FOUR
    } else {
        TWENTY
    }
}

/// The bands of the grid IPD and OPD turn: 11 of 20, 17 of 34.
pub(super) fn phase_bands(grid: usize) -> usize {
    if grid == THIRTY_FOUR {
        MAX_PHASE_BANDS
    } else {
        11
    }
}

/// One envelope's values on the grid.
#[derive(Debug, Clone, Copy)]
pub(super) struct Values {
    pub iid: [i32; MAX_BANDS],
    pub icc: [i32; MAX_BANDS],
    pub ipd: [i32; MAX_BANDS],
    pub opd: [i32; MAX_BANDS],
}

/// Envelope `e`'s values of `frame` on `grid`: IID and ICC by their modes (0 when off), IPD
/// and OPD by the IID mode's phase bands, 0 past them.
pub(super) fn values(frame: &Frame, e: usize, grid: usize) -> Values {
    let row = frame.values.get(e).copied().unwrap_or_default();
    let level = |mode: Option<u8>, raw: &[i8]| {
        let mut v = [0; MAX_BANDS];
        if let Some(m) = mode {
            let from = layout(m);
            for (o, &r) in v.iter_mut().zip(raw).take(from) {
                *o = i32::from(r);
            }
            v = to_grid(&v, from, grid);
        }
        v
    };
    let count = frame.phase_bands();
    let from = match count {
        0 => TWENTY,
        5 => 10,
        11 => TWENTY,
        _ => THIRTY_FOUR,
    };
    let phase = |raw: &[i8]| {
        let mut v = [0; MAX_BANDS];
        for (o, &r) in v.iter_mut().zip(raw).take(count) {
            *o = i32::from(r);
        }
        to_grid(&v, from, grid)
    };
    Values {
        iid: level(frame.header.iid, &row.iid),
        icc: level(frame.header.icc, &row.icc),
        ipd: phase(&row.ipd),
        opd: phase(&row.opd),
    }
}

/// The bands of a mode: 10, 20 or 34.
fn layout(mode: u8) -> usize {
    match mode % 3 {
        0 => 10,
        1 => TWENTY,
        _ => THIRTY_FOUR,
    }
}

/// Values of `from` bands on `to` bands: 10 to 20 by halves; between 20 and 34 each band the
/// weighted mean of its sources, truncated toward zero.
fn to_grid(v: &[i32; MAX_BANDS], from: usize, to: usize) -> [i32; MAX_BANDS] {
    if from == 10 {
        let mut twenty = [0; MAX_BANDS];
        for (b, o) in twenty.iter_mut().enumerate().take(TWENTY) {
            *o = v.get(b / 2).copied().unwrap_or(0);
        }
        return to_grid(&twenty, TWENTY, to);
    }
    if from == to {
        return *v;
    }
    let mut out = [0; MAX_BANDS];
    for (b, o) in out.iter_mut().enumerate().take(to) {
        let (sum, weight) = sources(to, b).fold((0i32, 0i32), |(s, w), (j, wj)| {
            (s + wj * v.get(j).copied().unwrap_or(0), w + wj)
        });
        if weight > 0 {
            *o = sum / weight;
        }
    }
    out
}

/// Band `b` of the `to`-band grid's sources on the other grid: (band, weight in twelfths).
fn sources(to: usize, b: usize) -> impl Iterator<Item = (usize, i32)> {
    let row: &[(u8, u8)] = if to == THIRTY_FOUR {
        PS_MIX_TO_34.get(b).map_or(&[], |r| r.as_slice())
    } else {
        PS_MIX_TO_20.get(b).map_or(&[], |r| r.as_slice())
    };
    row.iter()
        .filter(|&&(_, w)| w > 0)
        .map(|&(j, w)| (usize::from(j), i32::from(w)))
}

/// The last mixes carried from one grid to the other: each band the weighted mean of its
/// sources' mixes.
pub(super) fn carry(previous: &[Mix; MAX_BANDS], to: usize) -> [Mix; MAX_BANDS] {
    let mut out = [ZERO_MIX; MAX_BANDS];
    for (b, o) in out.iter_mut().enumerate().take(to) {
        let mut weight = 0.0f32;
        for (j, w) in sources(to, b) {
            let w = w as f32;
            weight += w;
            if let Some(m) = previous.get(j) {
                for (orow, mrow) in o.iter_mut().zip(m) {
                    for (oc, mc) in orow.iter_mut().zip(mrow) {
                        oc.re += w * mc.re;
                        oc.im += w * mc.im;
                    }
                }
            }
        }
        if weight > 0.0 {
            for c in o.iter_mut().flatten() {
                *c = Complex {
                    re: c.re / weight,
                    im: c.im / weight,
                };
            }
        }
    }
    out
}
