//! Choosing each plane's restoration type and each unit's filter, which the specification
//! leaves to the encoder.
//!
//! Units are 64 samples square, or 128 in frames of 1280 × 720 or more, chroma's the same in
//! chroma samples. For each unit, the Wiener filter estimated for it and the best self guided
//! set (each of the 16 tried with its least-squares projection) are applied exactly as the
//! decoder will, and their squared errors measured against the source. Each plane then takes
//! the type, of none, Wiener, self guided or switchable, whose total of squared error plus the
//! Lagrange multiplier times the bits is least: the units are gone through in the order the
//! tile codes them, each taking the filter that type allows with the least cost, its
//! coefficients counted against those of the plane's last unit of the same filter, and its
//! type at the odds of the default CDFs.

use std::collections::HashMap;

use super::code::{Refs, coefficients, unit_symbol};
use super::sgr::{self, Boxes, box_filter, params};
use super::{
    Piece, Restoration, Unit, filter_piece, kind, pieces, units_across, units_of_superblock,
};
use crate::cdf::{RESTORATION_TYPE, USE_SGRPROJ, USE_WIENER};
use crate::deblock::Area;
use crate::frame::FrameState;
use crate::parallel;
use crate::plane::Plane;
use crate::preset::Effort;
#[cfg(test)]
use crate::preset::Preset;
use crate::quant::Quantizer;
use crate::search::lambda;

/// What each filter does to one unit: its error with no filter, and the Wiener and the best
/// self guided filters with theirs.
struct Options {
    none: u64,
    wiener: (Unit, u64),
    sgr: (Unit, u64),
}

/// The restoration for `frame`, from its deblocked planes and CDEF's output.
#[cfg(test)]
pub(crate) fn choose(frame: &FrameState, deblocked: &[Plane; 3], cdef: &[Plane; 3]) -> Restoration {
    choose_on(frame, deblocked, cdef, (1, &Preset::SLOWEST.effort()))
}

/// [`choose`], each unit's filters tried on up to `threads` threads, as far as `effort` says.
pub(crate) fn choose_on(
    frame: &FrameState,
    deblocked: &[Plane; 3],
    cdef: &[Plane; 3],
    (threads, effort): (usize, &Effort),
) -> Restoration {
    let area = Area::of(frame);
    let mut lr = Restoration::none();
    lr.unit_shift = u8::from(frame.width * frame.height >= 1280 * 720);
    let lambda = lambda(&Quantizer::new(frame.bit_depth, frame.qindex));
    for plane in 0..3 {
        let (Some(d), Some(c), Some(source)) = (
            deblocked.get(plane),
            cdef.get(plane),
            frame.source.get(plane),
        ) else {
            continue;
        };
        let size = lr.unit_size(plane);
        let units = pieces(d, c, area, plane, size);
        let options: Vec<Options> = parallel::map(units.len(), threads, |i| {
            let unit = units.get(i).map_or(&[][..], Vec::as_slice);
            options(unit, source, (plane > 0, area.bit_depth), effort)
        });
        let order = coding_order(size, area, plane);
        let none: f64 = options.iter().map(|o| o.none as f64).sum();
        let mut best = (none, kind::NONE, vec![Unit::None; options.len()]);
        for frame_kind in [kind::WIENER, kind::SGRPROJ, kind::SWITCHABLE] {
            let (cost, units) = simulate(&options, &order, frame_kind, plane > 0, lambda);
            if cost < best.0 {
                best = (cost, frame_kind, units);
            }
        }
        if let (Some(k), Some(u)) = (lr.kind.get_mut(plane), lr.units.get_mut(plane)) {
            *k = best.1;
            *u = best.2;
        }
    }
    lr
}

/// The units of `plane`, by their index among the plane's units by rows, in the order the
/// tile codes them.
fn coding_order(unit_size: usize, area: Area, plane: usize) -> Vec<usize> {
    let (cols, _) = units_across(unit_size, area, plane);
    let mut order = Vec::new();
    for r in (0..area.mi_rows).step_by(16) {
        for c in (0..area.mi_cols).step_by(16) {
            for (row, col) in units_of_superblock(unit_size, area, plane, r, c) {
                order.push(row * cols + col);
            }
        }
    }
    order
}

/// The bits of `symbol` at the odds of `cdf`, laid out as 10.3 does.
fn symbol_bits(cdf: &[u16], symbol: usize) -> f64 {
    let hi = f64::from(cdf.get(symbol).copied().unwrap_or(1 << 15));
    let lo = if symbol == 0 {
        0.0
    } else {
        f64::from(cdf.get(symbol - 1).copied().unwrap_or(0))
    };
    -((hi - lo).max(1.0) / 32768.0).log2()
}

/// A plane of `frame_kind`: its cost, and each unit's filter, by rows.
fn simulate(
    options: &[Options],
    order: &[usize],
    frame_kind: u8,
    chroma: bool,
    lambda: f64,
) -> (f64, Vec<Unit>) {
    let cdf: &[u16] = match frame_kind {
        kind::WIENER => &USE_WIENER,
        kind::SGRPROJ => &USE_SGRPROJ,
        _ => &RESTORATION_TYPE,
    };
    let mut refs = Refs::default();
    let mut units = vec![Unit::None; options.len()];
    let mut total = 0.0;
    for &i in order {
        let Some(o) = options.get(i) else { continue };
        let mut choices = vec![(Unit::None, o.none)];
        if frame_kind != kind::SGRPROJ {
            choices.push(o.wiener);
        }
        if frame_kind != kind::WIENER {
            choices.push(o.sgr);
        }
        let mut best: Option<(f64, Unit, Refs)> = None;
        for (unit, error) in choices {
            let mut r = refs;
            let mut bits = 0u32;
            coefficients(&mut bits, unit, chroma, &mut r);
            let cost = error as f64
                + lambda * (f64::from(bits) + symbol_bits(cdf, unit_symbol(frame_kind, unit)));
            if best.as_ref().is_none_or(|b| cost < b.0) {
                best = Some((cost, unit, r));
            }
        }
        if let Some((cost, unit, r)) = best {
            total += cost;
            refs = r;
            if let Some(u) = units.get_mut(i) {
                *u = unit;
            }
        }
    }
    (total, units)
}

/// The squared error of `samples`, `piece`'s by rows, against `source`.
fn error(piece: &Piece, samples: &[i32], source: &Plane) -> u64 {
    let (w, _) = piece.size();
    samples
        .chunks(w.max(1))
        .enumerate()
        .map(|(i, line)| {
            line.iter()
                .enumerate()
                .map(|(j, &v)| {
                    let d = i64::from(v) - i64::from(source.at(piece.x0 + j, piece.y0 + i));
                    (d * d) as u64
                })
                .sum::<u64>()
        })
        .sum()
}

/// What each filter does to the unit made of `pieces`.
fn options(
    pieces: &[Piece],
    source: &Plane,
    (chroma, bit_depth): (bool, u8),
    effort: &Effort,
) -> Options {
    let total = |unit: Unit| -> u64 {
        pieces
            .iter()
            .map(|p| error(p, &filter_piece(p, unit, bit_depth), source))
            .sum()
    };
    let none = total(Unit::None);
    let taps = super::wiener::estimate_in(pieces, source, chroma, effort.wiener_rounds);
    let wiener = Unit::Wiener(taps);
    let wiener = (wiener, total(wiener));
    Options {
        none,
        wiener,
        sgr: best_sgr(pieces, source, bit_depth, effort.sgr_sets),
    }
}

/// The self guided set and projection with the least error over the unit made of `pieces`, of
/// `sets` of the 16 spread over them; none, at no error, with none tried.
fn best_sgr(pieces: &[Piece], source: &Plane, bit_depth: u8, sets: usize) -> (Unit, u64) {
    if sets == 0 {
        return (Unit::None, u64::MAX);
    }
    let boxes: Vec<Boxes> = pieces.iter().map(Boxes::new).collect();
    // Each box filter output, by pass, radius and scale, for every piece.
    let mut cache: HashMap<(usize, i32, i32), Vec<Vec<i32>>> = HashMap::new();
    let mut best = (Unit::None, u64::MAX);
    for set in Effort::spread(sets, 16) {
        let [r0, e0, r1, e1] = params(set);
        for (pass, r, e) in [(0, r0, e0), (1, r1, e1)] {
            if r > 0 {
                cache.entry((pass, r, e)).or_insert_with(|| {
                    pieces
                        .iter()
                        .zip(&boxes)
                        .map(|(p, b)| box_filter(p, b, (r, e), pass, bit_depth))
                        .collect()
                });
            }
        }
        let f0 = (r0 > 0).then(|| cache.get(&(0, r0, e0))).flatten();
        let f1 = (r1 > 0).then(|| cache.get(&(1, r1, e1))).flatten();
        let xqd = sgr::solve(pieces, f0.map(Vec::as_slice), f1.map(Vec::as_slice), source);
        let err: u64 = pieces
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let a = f0.and_then(|f| f.get(i)).map(Vec::as_slice);
                let b = f1.and_then(|f| f.get(i)).map(Vec::as_slice);
                error(p, &sgr::project(p, a, b, xqd, bit_depth), source)
            })
            .sum();
        if err < best.1 {
            best = (Unit::Sgr { set, xqd }, err);
        }
    }
    best
}
