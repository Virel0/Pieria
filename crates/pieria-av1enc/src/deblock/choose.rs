//! Choosing a frame's loop filter levels, which the specification leaves to the encoder: the
//! levels whose filtered reconstruction is nearest the source by squared error, since the
//! levels cost the same bits whatever they are. Luma's two levels are searched together, then
//! the horizontal one alone with the vertical edges already filtered; each chroma plane's
//! level on its own. Sharpness stays 0.

use super::{Area, LoopFilter, MAX_LEVEL, filter_plane};
use crate::frame::FrameState;
use crate::plane::Plane;

/// The levels for `frame`, whose reconstruction is not yet filtered.
#[cfg(test)]
pub(crate) fn choose(frame: &FrameState) -> LoopFilter {
    choose_to(frame, 1)
}

/// [`choose`], each search stopping once its step would fall below `last`.
pub(crate) fn choose_to(frame: &FrameState, last: u8) -> LoopFilter {
    let area = Area::of(frame);
    let start = (frame.qindex / 6).min(MAX_LEVEL);
    let mut lf = LoopFilter::default();
    let [recon, ..] = &frame.recon;
    let [source, ..] = &frame.source;
    let luma = |lf: LoopFilter| -> u64 {
        let mut p = recon.clone();
        filter_plane(&mut p, 0, 0, &frame.grid, area, lf);
        filter_plane(&mut p, 0, 1, &frame.grid, area, lf);
        error(&p, source, frame.visible(0))
    };
    let (both, _) = search(start, last, |l| {
        luma(LoopFilter {
            level: [l, l, 0, 0],
            sharpness: 0,
        })
    });
    // The horizontal level alone, from the frame with its vertical edges filtered.
    let mut vertical = recon.clone();
    let fixed = LoopFilter {
        level: [both, both, 0, 0],
        sharpness: 0,
    };
    filter_plane(&mut vertical, 0, 0, &frame.grid, area, fixed);
    let (horizontal, _) = search(both, last, |l| {
        let mut p = vertical.clone();
        let lf = LoopFilter {
            level: [both, l, 0, 0],
            sharpness: 0,
        };
        filter_plane(&mut p, 0, 1, &frame.grid, area, lf);
        error(&p, source, frame.visible(0))
    });
    lf.level[0] = both;
    lf.level[1] = horizontal;
    if both == 0 && horizontal == 0 {
        // The chroma levels go out only with a luma level, and the filter runs only then.
        return lf;
    }
    for plane in 1..3 {
        let (Some(recon), Some(source)) = (frame.recon.get(plane), frame.source.get(plane)) else {
            continue;
        };
        let (l, _) = search(start, last, |l| {
            let mut p = recon.clone();
            let mut trial = lf;
            if let Some(slot) = trial.level.get_mut(plane + 1) {
                *slot = l;
            }
            filter_plane(&mut p, plane, 0, &frame.grid, area, trial);
            filter_plane(&mut p, plane, 1, &frame.grid, area, trial);
            error(&p, source, frame.visible(plane))
        });
        if let Some(slot) = lf.level.get_mut(plane + 1) {
            *slot = l;
        }
    }
    lf
}

/// The level from 0 to 63 with the least `cost`, by steps from `start` that halve from 8
/// down to `last` (1 to 8), moving to whichever neighbour costs less; 0 is always tried.
fn search(start: u8, last: u8, mut cost: impl FnMut(u8) -> u64) -> (u8, u64) {
    let mut known = [None; MAX_LEVEL as usize + 1];
    let mut eval = |l: u8, known: &mut [Option<u64>]| -> u64 {
        match known.get(usize::from(l)).copied().flatten() {
            Some(c) => c,
            None => {
                let c = cost(l);
                if let Some(k) = known.get_mut(usize::from(l)) {
                    *k = Some(c);
                }
                c
            }
        }
    };
    let mut best = (start, eval(start, &mut known));
    let zero = eval(0, &mut known);
    if zero < best.1 {
        best = (0, zero);
    }
    let mut step = 8u8;
    while step >= last.max(1) {
        let mut moved = false;
        for l in [best.0.saturating_sub(step), best.0.saturating_add(step)] {
            let l = l.min(MAX_LEVEL);
            let c = eval(l, &mut known);
            if c < best.1 {
                best = (l, c);
                moved = true;
            }
        }
        if !moved {
            step /= 2;
        }
    }
    best
}

/// The squared error of `recon` against `source` over the visible `size` of the plane.
pub(crate) fn error(recon: &Plane, source: &Plane, size: (usize, usize)) -> u64 {
    let (w, h) = size;
    let mut total = 0u64;
    for y in 0..h {
        for (&a, &b) in recon.row(0, y, w).iter().zip(source.row(0, y, w)) {
            let d = i64::from(a) - i64::from(b);
            total += (d * d) as u64;
        }
    }
    total
}

/// Levels that follow the quantizer alone, where [`choose_to`]'s search starts: for presets
/// that have no time to search.
pub(crate) fn by_quantizer(qindex: u8) -> LoopFilter {
    let level = (qindex / 6).min(MAX_LEVEL);
    LoopFilter {
        level: [level; 4],
        sharpness: 0,
    }
}

/// The levels a frame at `qindex` takes without a search: [`by_quantizer`]'s, or for
/// [`crate::Preset::LIVE`] (`live`) those with chroma's half as strong again
/// (`docs/decisions/av1-encoder.md`).
pub(crate) fn levels_for(qindex: u8, live: bool) -> LoopFilter {
    let mut lf = by_quantizer(qindex);
    if let (true, [_, _, chroma @ ..]) = (live, &mut lf.level) {
        for level in chroma {
            *level = (*level + *level / 2).min(MAX_LEVEL);
        }
    }
    lf
}
