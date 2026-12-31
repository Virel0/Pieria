//! Choosing a frame's CDEF strengths and each 64 × 64 block's set, which the specification
//! leaves to the encoder.
//!
//! Every 8 × 8 block CDEF would filter is filtered with each pair of strengths of
//! [`CANDIDATES`], luma and chroma apart, and the squared error against the source summed per
//! 64 × 64 block. Sets of luma and chroma strengths are then picked greedily: each new set is
//! the pair that lowers the frame's error most, every block taking whichever set suits it
//! best; then each set is chosen again for the blocks that took it, twice over. Of the frames
//! with 1, 2, 4 and 8 sets, the one whose error plus the Lagrange multiplier times its bits
//! (`cdef_idx` in each block that codes one, and the strengths in the header) is least wins.
//! The damping grows with the quantizer: 3 up to `base_q_idx` 63, then 4, 5 and 6 every 64.

use super::gather::{self, Gathered};
use super::{At, Cdef, Choices, Strength, chroma_strengths, direction, luma_strengths};
use crate::deblock::Area;
use crate::frame::FrameState;
use crate::parallel;
use crate::plane::Plane;
use crate::preset::Effort;
#[cfg(test)]
use crate::preset::Preset;
use crate::quant::Quantizer;
use crate::search::lambda;

/// The pairs of primary and secondary strengths tried, luma and chroma alike: primary
/// strengths spread over 0 to 15 with every secondary strength.
const CANDIDATES: [Strength; 32] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (0, 4),
    (1, 0),
    (1, 1),
    (1, 2),
    (1, 4),
    (2, 0),
    (2, 1),
    (2, 2),
    (2, 4),
    (4, 0),
    (4, 1),
    (4, 2),
    (4, 4),
    (6, 0),
    (6, 1),
    (6, 2),
    (6, 4),
    (8, 0),
    (8, 1),
    (8, 2),
    (8, 4),
    (11, 0),
    (11, 1),
    (11, 2),
    (11, 4),
    (15, 0),
    (15, 1),
    (15, 2),
    (15, 4),
];

/// Sets of luma and chroma strengths.
type Sets = Vec<(Strength, Strength)>;

/// Header bits of each set: two strengths of 4 bits and two of 2.
const SET_BITS: f64 = 12.0;

/// The squared errors of one 64 × 64 block that codes `cdef_idx`, with each candidate.
struct Errors {
    luma: [u64; 32],
    chroma: [u64; 32],
}

/// The strengths and choices for `frame`, whose reconstruction is deblocked and holds
/// `frame.grid`'s blocks.
#[cfg(test)]
pub(crate) fn choose(frame: &FrameState) -> (Cdef, Choices) {
    choose_on(frame, 1, &Preset::SLOWEST.effort())
}

/// [`choose`], the 64 × 64 blocks' errors measured on up to `threads` threads, with the pairs
/// of strengths and the rounds of choosing again of `effort`; or, for the fast search,
/// [`by_quantizer`], which measures nothing.
pub(crate) fn choose_on(frame: &FrameState, threads: usize, effort: &Effort) -> (Cdef, Choices) {
    if effort.fast {
        let (_, choices) = by_quantizer(frame);
        return (set_for(frame.qindex, effort.live), choices);
    }
    let cands = effort.cdef_candidates();
    let area = Area::of(frame);
    let damping = 3 + (frame.qindex >> 6);
    let cols = area.mi_cols.div_ceil(16);
    let rows = area.mi_rows.div_ceil(16);
    let mut idx = vec![-1i8; cols * rows];
    let mut blocks = Vec::new();
    let found = parallel::map(cols * rows, threads, |i| {
        let (r, c) = ((i / cols) * 16, (i % cols) * 16);
        errors(frame, (area, damping), (r, c), &cands)
    });
    for (i, (slot, errors)) in idx.iter_mut().zip(found).enumerate() {
        if let Some(errors) = errors {
            *slot = 0;
            blocks.push((i, errors));
        }
    }
    // The cheapest frame so far: its cost, its sets, and the set each block takes.
    let mut best: Option<(f64, Sets, Vec<usize>)> = None;
    let lambda = lambda(&Quantizer::new(frame.bit_depth, frame.qindex));
    let mut sets: Vec<(usize, usize)> = Vec::new();
    for bits in 0..4u8 {
        while sets.len() < 1 << bits {
            sets.push(next_set(&blocks, &sets, &cands));
        }
        let mut chosen = sets.clone();
        let mut pick = assign(&blocks, &chosen);
        for _ in 0..effort.cdef_refine {
            refine(&blocks, &pick, &mut chosen, &cands);
            pick = assign(&blocks, &chosen);
        }
        let error: u64 = blocks
            .iter()
            .zip(&pick)
            .map(|((_, e), &s)| cost(e, chosen.get(s).copied().unwrap_or((0, 0))))
            .sum();
        let bits_total = f64::from(bits) * blocks.len() as f64 + SET_BITS * chosen.len() as f64;
        let total = error as f64 + lambda * bits_total;
        if best.as_ref().is_none_or(|b| total < b.0) {
            let strengths = chosen
                .iter()
                .map(|&(y, uv)| (candidate(y), candidate(uv)))
                .collect();
            best = Some((total, strengths, pick));
        }
        if blocks.len() < 2 << bits {
            break;
        }
    }
    let mut cdef = Cdef {
        damping,
        ..Cdef::default()
    };
    if let Some((_, strengths, pick)) = best {
        cdef.bits = strengths.len().trailing_zeros() as u8;
        for (k, (y, uv)) in strengths.into_iter().enumerate() {
            if let (Some(sy), Some(suv)) = (cdef.y.get_mut(k), cdef.uv.get_mut(k)) {
                *sy = y;
                *suv = uv;
            }
        }
        for ((i, _), s) in blocks.iter().zip(pick) {
            if let Some(slot) = idx.get_mut(*i) {
                *slot = s as i8;
            }
        }
    }
    (cdef, Choices { cols, idx })
}

/// The luma strengths a frame at `qindex` takes without a search: a primary strength of a
/// sixteenth of the quantizer index, rounded, 15 at most, and a secondary strength of 2.
pub(crate) fn luma_by_quantizer(qindex: u8) -> Strength {
    (((u16::from(qindex) + 8) / 16).min(15) as u8, 2)
}

/// One set of strengths for the whole of `frame`, from its quantizer alone, for presets
/// with no time to measure any: luma as [`luma_by_quantizer`] gives, chroma left as it is.
/// Every 64 × 64 block that codes a `cdef_idx` takes the set.
pub(crate) fn by_quantizer(frame: &FrameState) -> (Cdef, Choices) {
    let area = Area::of(frame);
    let cols = area.mi_cols.div_ceil(16);
    let rows = area.mi_rows.div_ceil(16);
    let coded = |i: usize| {
        let (r0, c0) = ((i / cols) * 16, (i % cols) * 16);
        let across = c0..(c0 + 16).min(area.mi_cols);
        (r0..(r0 + 16).min(area.mi_rows)).any(|r| across.clone().any(|c| !frame.grid.skip(r, c)))
    };
    let idx = (0..cols * rows).map(|i| if coded(i) { 0 } else { -1 });
    let idx = idx.collect();
    (set_by_quantizer(frame.qindex), Choices { cols, idx })
}

/// [`by_quantizer`]'s set, for a frame at `qindex`.
pub(crate) fn set_by_quantizer(qindex: u8) -> Cdef {
    let mut cdef = Cdef {
        damping: 3 + (qindex >> 6),
        ..Cdef::default()
    };
    if let Some(y) = cdef.y.first_mut() {
        *y = luma_by_quantizer(qindex);
    }
    cdef
}

/// The set a frame at `qindex` takes without a search: [`set_by_quantizer`]'s, or for
/// [`crate::Preset::LIVE`] (`live`) that with half the primary strength, which measured
/// fewer bytes at the same VMAF on every clip and as many at the same SSIM
/// (`docs/decisions/av1-encoder.md`).
pub(crate) fn set_for(qindex: u8, live: bool) -> Cdef {
    let mut cdef = set_by_quantizer(qindex);
    if let (true, Some(y)) = (live, cdef.y.first_mut()) {
        y.0 /= 2;
    }
    cdef
}

fn candidate(i: usize) -> Strength {
    CANDIDATES.get(i).copied().unwrap_or((0, 0))
}

/// A block's error with the set of luma candidate `y` and chroma candidate `uv`.
fn cost(e: &Errors, (y, uv): (usize, usize)) -> u64 {
    e.luma.get(y).copied().unwrap_or(u64::MAX / 4)
        + e.chroma.get(uv).copied().unwrap_or(u64::MAX / 4)
}

/// The set of each block among `sets` that gives it the least error.
fn assign(blocks: &[(usize, Errors)], sets: &[(usize, usize)]) -> Vec<usize> {
    blocks
        .iter()
        .map(|(_, e)| {
            (0..sets.len())
                .min_by_key(|&s| cost(e, sets.get(s).copied().unwrap_or((0, 0))))
                .unwrap_or(0)
        })
        .collect()
}

/// The pair of candidates of `cands` that, added to `sets`, leaves the least error over
/// `blocks`.
fn next_set(
    blocks: &[(usize, Errors)],
    sets: &[(usize, usize)],
    cands: &[usize],
) -> (usize, usize) {
    let current: Vec<u64> = blocks
        .iter()
        .map(|(_, e)| sets.iter().map(|&s| cost(e, s)).min().unwrap_or(u64::MAX))
        .collect();
    let mut best = ((0, 0), u64::MAX);
    for &y in cands {
        for &uv in cands {
            let total: u64 = blocks
                .iter()
                .zip(&current)
                .map(|((_, e), &now)| now.min(cost(e, (y, uv))))
                .sum();
            if total < best.1 {
                best = ((y, uv), total);
            }
        }
    }
    best.0
}

/// Chooses each set of `sets` again, luma and chroma apart, as the candidates of `cands` with
/// the least error over the blocks `pick` gives it.
fn refine(
    blocks: &[(usize, Errors)],
    pick: &[usize],
    sets: &mut [(usize, usize)],
    cands: &[usize],
) {
    for (s, set) in sets.iter_mut().enumerate() {
        let mine: Vec<&Errors> = blocks
            .iter()
            .zip(pick)
            .filter(|&(_, &p)| p == s)
            .map(|((_, e), _)| e)
            .collect();
        if mine.is_empty() {
            continue;
        }
        let least = |part: fn(&Errors) -> &[u64; 32]| {
            cands
                .iter()
                .copied()
                .min_by_key(|&k| {
                    mine.iter()
                        .map(|e| part(e).get(k).copied().unwrap_or(0))
                        .sum::<u64>()
                })
                .unwrap_or(0)
        };
        *set = (least(|e| &e.luma), least(|e| &e.chroma));
    }
}

/// The errors of the 64 × 64 block at 4 × 4 block `r`, `c` with each candidate of `cands`, if
/// it codes a `cdef_idx` (it holds a block that isn't skipped); its 8 × 8 blocks that are
/// skipped whole aren't filtered and don't count.
fn errors(
    frame: &FrameState,
    (area, damping): (Area, u8),
    (r0, c0): (usize, usize),
    cands: &[usize],
) -> Option<Errors> {
    let rows = r0..(r0 + 16).min(area.mi_rows);
    let cols = c0..(c0 + 16).min(area.mi_cols);
    let coded = rows
        .clone()
        .any(|r| cols.clone().any(|c| !frame.grid.skip(r, c)));
    if !coded {
        return None;
    }
    let mut e = Errors {
        luma: [0; 32],
        chroma: [0; 32],
    };
    let [y, u, v] = &frame.recon;
    let [sy, su, sv] = &frame.source;
    for r in rows.step_by(2) {
        for c in cols.clone().step_by(2) {
            if super::skipped(&frame.grid, r, c) {
                continue;
            }
            let block = direction(y, c * 4, r * 4, area.bit_depth);
            let at = At { r, c, area };
            // Each plane's neighbours along the block's direction, and along direction 0,
            // which a primary strength of 0 takes; each gathered when first needed.
            let mut gathered: [[Option<Gathered>; 2]; 3] = Default::default();
            for &k in cands {
                let s = candidate(k);
                let f = luma_strengths(s, block.dir, block.var, damping, area.bit_depth);
                let luma = measure(&mut gathered[0], (y, sy, 0), at, f, frame.visible(0));
                let f = chroma_strengths(s, block.dir, damping, area.bit_depth);
                let [_, gu, gv] = &mut gathered;
                let chroma = measure(gu, (u, su, 1), at, f, frame.visible(1))
                    + measure(gv, (v, sv, 2), at, f, frame.visible(2));
                if let (Some(l), Some(ch)) = (e.luma.get_mut(k), e.chroma.get_mut(k)) {
                    *l += luma;
                    *ch += chroma;
                }
            }
        }
    }
    Some(e)
}

/// The squared error against `source` of the block `at` of `plane` of `input` filtered with
/// `f`, over the visible `size` of the plane, from the neighbours gathered in `cache` along
/// `f`'s direction (the block's, or 0), gathering them first if need be.
fn measure(
    cache: &mut [Option<Gathered>; 2],
    (input, source, plane): (&Plane, &Plane, usize),
    at: At,
    f: super::Filter,
    size: (usize, usize),
) -> u64 {
    let slot = usize::from(f.dir == 0);
    let Some(entry) = cache.get_mut(slot) else {
        return 0;
    };
    let g = entry.get_or_insert_with(|| gather::gather(input, plane, at, f.dir));
    gather::error(g, source, f, size)
}
