//! The block layer (clause 7.1.4): an intra block's DC differential and the run-level coded
//! coefficients of any block, chosen at random from what the code tables hold.

use super::layers::Pic;
use super::{Rng, Writer};
use crate::tables::small::{TTMB_ROWS, Transform, subblkpat_code, ttblk_code, ttmb_code};
use crate::tables::{CodingSet, TABLES, dc};

/// The escape mode 3 code sizes a picture or slice has settled on.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Escape(Option<(u32, u32)>);

/// The index of the rate tables for `pquant`.
pub(super) fn rate(pquant: u8) -> usize {
    match pquant {
        0..=4 => 0,
        5..=12 => 1,
        _ => 2,
    }
}

/// Writes coefficients in coded order from `first` on, in a block or subblock of `size`.
pub(super) fn coefficients(
    w: &mut Writer,
    p: &Pic<'_>,
    set: &CodingSet,
    escape: &mut Escape,
    (first, size): (usize, usize),
    rng: &mut Rng,
) {
    let last_from = set.start_of_last as usize;
    let total = set.runs.len();
    let mut position = first;
    let count = 1 + rng.below(4);
    // Levels small enough that the inverse transform stays in the range annex A keeps.
    let widest = if p.varies { 31 } else { u32::from(p.pquant) };
    let cap = (200 / (2 * widest + 1)).max(1) as usize;
    for n in 0..count {
        let last = n + 1 == count;
        // An index of the right kind whose run leaves room for what follows.
        let room = size - position - 1;
        let room = if last {
            room
        } else {
            room.saturating_sub((count - n - 1) as usize)
        };
        let pick = (0..32).find_map(|_| {
            let index = if last {
                last_from + rng.below((total - last_from) as u32) as usize
            } else {
                rng.below(last_from as u32) as usize
            };
            (usize::from(set.runs[index]) <= room && usize::from(set.levels[index]) <= cap)
                .then_some(index)
        });
        // The first index of each kind is a run of 0 and a level of 1.
        let index = pick.unwrap_or(if last { last_from } else { 0 });
        let (run, level) = (usize::from(set.runs[index]), usize::from(set.levels[index]));
        let code = |w: &mut Writer, i: usize| w.put(set.raw[i].0, u32::from(set.raw[i].1));
        let delta_level = usize::from(*set.delta_level[usize::from(last)].get(run).unwrap_or(&0));
        let delta_run = usize::from(*set.delta_run[usize::from(last)].get(level).unwrap_or(&0));
        match rng.below(12) {
            // Escape mode 3: fixed length codes, their sizes coded at the first.
            0 => {
                code(w, total);
                w.code("00");
                w.bit(last);
                let (level_size, run_size) = *escape.0.get_or_insert_with(|| {
                    let conservative = p.pquant < 8 || p.varies;
                    let level_size = if conservative { 5 } else { 4 };
                    if conservative {
                        w.put(level_size, 3);
                    } else {
                        w.code("001");
                    }
                    w.put(3, 2);
                    (level_size, 6)
                });
                let run = rng.below(1 << run_size).min(room as u32);
                w.put(run, run_size);
                w.bit(rng.one_in(2));
                w.put(
                    1 + rng.below(((1 << level_size) - 1).min(cap as u32)),
                    level_size,
                );
                position += run as usize + 1;
            }
            // Mode 1: the level grows by the table's most at this run.
            1 if delta_level > 0 && level + delta_level <= cap => {
                code(w, total);
                w.code("1");
                code(w, index);
                w.bit(rng.one_in(2));
                position += run + 1;
            }
            // Mode 2: the run grows by the table's most at this level, and one.
            2 if run + delta_run < room => {
                code(w, total);
                w.code("01");
                code(w, index);
                w.bit(rng.one_in(2));
                position += run + delta_run + 2;
            }
            _ => {
                code(w, index);
                w.bit(rng.one_in(2));
                position += run + 1;
            }
        }
    }
}

/// Writes an intra block: its DC differential, and AC coefficients where `coded`.
pub(super) fn intra(
    w: &mut Writer,
    p: &Pic<'_>,
    escape: &mut Escape,
    (luma, coded, mquant, intra_picture): (bool, bool, u8, bool),
    rng: &mut Rng,
) {
    let (codes, lens): (&[u32], &[u8]) = match (p.transdctab, luma) {
        (false, true) => (&dc::DC_LOW_LUMA_CODES, &dc::DC_LOW_LUMA_LENS),
        (false, false) => (&dc::DC_LOW_CHROMA_CODES, &dc::DC_LOW_CHROMA_LENS),
        (true, true) => (&dc::DC_HIGH_LUMA_CODES, &dc::DC_HIGH_LUMA_LENS),
        (true, false) => (&dc::DC_HIGH_CHROMA_CODES, &dc::DC_HIGH_CHROMA_LENS),
    };
    // Small differences mostly, so that pictures stay within the sample range; the escape
    // now and then.
    let differential = if rng.one_in(40) {
        119
    } else {
        rng.below(6) as usize
    };
    w.symbol(codes, lens, differential);
    if differential == 119 {
        let size = match mquant {
            1 => 10,
            2 => 9,
            _ => 8,
        };
        w.put(rng.below(24), size);
        w.bit(rng.one_in(2));
    } else if differential != 0 {
        match mquant {
            1 => w.put(rng.below(4), 2),
            2 => w.put(rng.below(2), 1),
            _ => {}
        }
        w.bit(rng.one_in(2));
    }
    if coded {
        let index = if intra_picture {
            p.transacfrm2
        } else {
            p.transacfrm
        };
        let set = if luma {
            TABLES.coding_set(true, index, p.pqindex)
        } else {
            TABLES.coding_set(false, p.transacfrm, p.pqindex)
        };
        coefficients(w, p, set, escape, (1, 64), rng);
    }
}

/// How a macroblock's inter blocks are told their transforms.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Transforms {
    /// The row of the `TTMB` tables the macroblock chose, if it has a `TTMB`.
    ttmb: Option<usize>,
    started: bool,
}

/// Writes `TTMB` where the macroblock has one.
pub(super) fn ttmb(w: &mut Writer, p: &Pic<'_>, any_coded: bool, rng: &mut Rng) -> Transforms {
    let mut t = Transforms::default();
    if p.c.vstransform && !p.ttmbf && any_coded {
        let row = rng.below(16) as usize;
        w.code(ttmb_code(rate(p.pquant), row));
        t.ttmb = Some(row);
    }
    t
}

/// Writes a coded inter block: its transform and subblock pattern as the macroblock's
/// signalling has them, then each coded subblock's coefficients.
pub(super) fn inter(
    w: &mut Writer,
    p: &Pic<'_>,
    t: &mut Transforms,
    escape: &mut Escape,
    rng: &mut Rng,
) {
    let first = !std::mem::replace(&mut t.started, true);
    let rate = rate(p.pquant);
    let halves = |w: &mut Writer, rng: &mut Rng| -> u32 {
        // Table 68.
        let pattern = 1 + rng.below(3);
        w.code(["", "10", "11", "0"][pattern as usize]);
        pattern
    };
    let frame = [
        Transform::T8x8,
        Transform::T8x4,
        Transform::T4x8,
        Transform::T4x4,
    ];
    let (transform, pattern) = match t.ttmb {
        None if p.c.vstransform && p.ttmbf => (frame[usize::from(p.ttfrm)], None),
        None => (Transform::T8x8, None),
        Some(row) if first => (
            TTMB_ROWS[row].transform,
            Some(u32::from(TTMB_ROWS[row].pattern)),
        ),
        Some(row) if TTMB_ROWS[row].macroblock => (TTMB_ROWS[row].transform, None),
        Some(_) => {
            let row = rng.below(8) as usize;
            w.code(ttblk_code(rate, row));
            (
                TTMB_ROWS[row].transform,
                Some(u32::from(TTMB_ROWS[row].pattern)),
            )
        }
    };
    let (count, coded, size) = match (transform, pattern) {
        (Transform::T8x8, _) => (1, 1, 64),
        (Transform::T4x4, _) => {
            let pattern = 1 + rng.below(15);
            w.code(subblkpat_code(rate, pattern as usize));
            (4, pattern, 16)
        }
        (_, Some(pattern)) => (2, pattern, 32),
        (_, None) => (2, halves(w, rng), 32),
    };
    let set = TABLES.coding_set(false, p.transacfrm, p.pqindex);
    for sub in 0..count {
        if coded >> (count - 1 - sub) & 1 == 1 {
            coefficients(w, p, set, escape, (0, size), rng);
        }
    }
}
