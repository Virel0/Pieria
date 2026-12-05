//! The writer's audio blocks: side information, exponents and random mantissas.

use super::{Rng, Spec, Writer, ext, strategy};
use crate::allocation::{self, BINS, Delta, Params};
use crate::eac3::aht::HEBAP;
use crate::exponents::{channel_groups, group_size};
use crate::tables::{BAP, FAST_GAIN};

/// The coupling channel's set and the LFE channel's.
const CPL: usize = 5;
const LFE: usize = 6;

/// A channel's exponents and bins, as the writer keeps them.
#[derive(Clone, Copy)]
pub(crate) struct Exps {
    pub(crate) values: [u8; BINS],
    pub(crate) start: usize,
    pub(crate) end: usize,
}

impl Default for Exps {
    fn default() -> Self {
        Self {
            values: [0; BINS],
            start: 0,
            end: 0,
        }
    }
}

/// What the writer carries from block to block.
#[derive(Default)]
pub(crate) struct State {
    pub(crate) sets: [Exps; 7],
    /// The coupling channel's fast and slow leak, as the model takes them.
    leak: (i32, i32),
}

/// Grouped mantissas waiting for the rest of their group: where the group's code goes, its
/// width, the levels, the codes so far and how many make a group.
struct Pending {
    at: usize,
    width: u32,
    levels: u32,
    codes: Vec<u32>,
    size: usize,
}

/// Writes block `blk`.
pub(crate) fn block(
    w: &mut Writer,
    spec: &Spec,
    rng: &mut Rng,
    state: &mut State,
    blk: usize,
    full: usize,
) {
    if spec.short {
        (0..full).for_each(|_| w.flag(blk % 2 == 1));
    }
    (0..full).for_each(|_| w.flag(false)); // dithflag
    w.flag(spec.dynrng.is_some());
    if let Some(code) = spec.dynrng {
        w.put(u32::from(code), 8);
    }
    if spec.acmod == 0 {
        w.flag(false);
    }
    ext::spx(w, spec, rng, blk, full);
    if spec.ecpl.is_some() {
        ext::ecpl(w, spec, rng, blk, full);
    } else {
        coupling(w, spec, rng, blk, full);
    }
    if spec.acmod == 2 {
        if blk == 0 {
            let n = ext::rematrix_bands(spec);
            (0..n).for_each(|_| w.flag(rng.below(2) == 1));
        } else {
            w.flag(false); // rematstr
        }
    }
    if strategy(spec, blk) != 0 {
        exponent_fields(w, spec, rng, state, blk, full);
    }
    if spec.stream_type == 0 {
        w.flag(false); // convsnroffste
    }
    if spec.coupling.is_some() {
        if blk == 0 {
            let (fast, slow) = (rng.below(8), rng.below(8));
            w.put(fast, 3);
            w.put(slow, 3);
            state.leak = (((fast as i32) << 8) + 768, ((slow as i32) << 8) + 768);
        } else {
            w.flag(false); // cplleake
        }
    }
    mantissas(w, spec, rng, state, full, blk);
}

/// The coupling strategy in block 0, and coordinates in blocks 0 and 3.
fn coupling(w: &mut Writer, spec: &Spec, rng: &mut Rng, blk: usize, full: usize) {
    let Some((begin, end, default)) = spec.coupling else {
        return;
    };
    if blk == 0 {
        w.flag(false); // ecplinu
        if spec.acmod == 2 {
            w.flag(false); // phsflginu
        } else {
            (0..full).for_each(|_| w.flag(true));
        }
        w.put(begin as u32, 4);
        if spec.spx.is_none() {
            w.put(end as u32, 4);
        }
        w.flag(!default);
        if !default {
            for sub in begin + 1..ext::cpl_end(spec, end) {
                w.flag(sub % 3 != 0);
            }
        }
    }
    let bands = bands(begin, ext::cpl_end(spec, end), default);
    for _ in 0..full {
        if blk != 0 {
            w.flag(blk == 3); // cplcoe
        }
        if blk == 0 || blk == 3 {
            w.put(rng.below(4), 2);
            for _ in 0..bands {
                w.put(rng.below(16), 4);
                w.put(rng.below(16), 4);
            }
        }
    }
}

/// How many coupling bands sub-bands `begin` to before `end` make, with the structure written.
fn bands(begin: usize, end: usize, default: bool) -> usize {
    const DEFAULT: [bool; 18] = [
        false, false, false, false, false, false, false, false, true, false, true, true, false,
        true, true, true, true, true,
    ];
    1 + (begin + 1..end)
        .filter(|&sub| !if default { DEFAULT[sub] } else { sub % 3 != 0 })
        .count()
}

/// Bandwidths and exponents of every channel, all new.
fn exponent_fields(
    w: &mut Writer,
    spec: &Spec,
    rng: &mut Rng,
    state: &mut State,
    blk: usize,
    full: usize,
) {
    let size = group_size(strategy(spec, blk)).unwrap_or(1);
    let cpl = ext::cpl_bins(spec);
    if cpl.is_none() && spec.spx.is_none() {
        (0..full).for_each(|_| w.put(u32::from(spec.bandwidth), 6));
    }
    if let Some((start, end)) = cpl {
        let abs = (6 + rng.below(4)).min(u32::from(spec.quietest) / 2);
        w.put(abs, 4);
        state.sets[CPL] = exponents(
            w,
            rng,
            (abs as u8 * 2, spec.quietest),
            start,
            (end - start) / (3 * size),
            size,
        );
        state.sets[CPL].end = end;
    }
    let end = match (cpl, spec.spx) {
        (Some(b), _) => b.0,
        (None, Some(s)) => s.begin_bin(),
        (None, None) => 37 + 3 * (usize::from(spec.bandwidth) + 12),
    };
    for set in state.sets.iter_mut().take(full) {
        let abs = 2 + rng.below(6);
        w.put(abs, 4);
        *set = exponents(
            w,
            rng,
            (abs as u8, spec.quietest),
            1,
            channel_groups(end, size),
            size,
        );
        (set.values[0], set.start, set.end) = (abs as u8, 0, end);
        w.put(rng.below(4), 2); // gainrng
    }
    if spec.lfe {
        let abs = 3 + rng.below(4);
        w.put(abs, 4);
        let lfe = &mut state.sets[LFE];
        *lfe = exponents(w, rng, (abs as u8, spec.quietest), 1, 2, 1);
        (lfe.values[0], lfe.start, lfe.end) = (abs as u8, 0, 7);
    }
}

/// Writes `groups` groups of exponent differences from `first`, from bin `start` on, none past
/// `quietest`.
pub(crate) fn exponents(
    w: &mut Writer,
    rng: &mut Rng,
    (first, quietest): (u8, u8),
    start: usize,
    groups: usize,
    size: usize,
) -> Exps {
    let mut e = Exps {
        start,
        ..Exps::default()
    };
    let mut value = i32::from(first);
    let mut bin = start;
    for _ in 0..groups {
        let mut code = 0;
        for _ in 0..3 {
            // A walk that drifts towards quieter bins and stays from 0 to `quietest`.
            let mut diff = (rng.below(5) as i32 - 2 + i32::from(rng.below(3) == 0)).min(2);
            if !(0..=i32::from(quietest)).contains(&(value + diff)) {
                diff = -diff;
            }
            value += diff;
            code = code * 5 + (diff + 2) as u32;
            for slot in e.values.iter_mut().skip(bin).take(size) {
                *slot = value as u8;
            }
            bin += size;
        }
        w.put(code, 7);
    }
    e
}

/// A set's bit allocation pointers, from its exponents and the frame's parameters: AC-3's, or
/// high-efficiency ones for the adaptive hybrid transform.
pub(crate) fn baps(spec: &Spec, e: &Exps, leak: Option<(i32, i32)>, hebap: bool) -> [u8; BINS] {
    let params = Params::new([2, 1, 1, 2, 7], spec.fscod);
    let channel = allocation::Channel {
        exponents: &e.values,
        start: e.start,
        end: e.end,
        fast_gain: FAST_GAIN[4],
        snr_offset: ((i32::from(spec.snr.0) - 15) * 16 + i32::from(spec.snr.1)) * 4,
        leak,
        delta: &Delta::default(),
    };
    let mut bap = [0u8; BINS];
    let table = if hebap { &HEBAP } else { &BAP };
    allocation::allocate_with(&params, &channel, table, &mut bap).unwrap();
    bap
}

/// Random mantissas for every channel in the stream's order: each full-bandwidth channel, the
/// coupling channel after the first, then LFE; grouped as 6.3.5 says.
fn mantissas(w: &mut Writer, spec: &Spec, rng: &mut Rng, state: &State, full: usize, blk: usize) {
    let mut pending: [Option<Pending>; 3] = [None, None, None];
    let mut order: Vec<usize> = (0..full).collect();
    if spec.coupling.is_some() {
        order.insert(1, CPL);
    }
    if spec.lfe {
        order.push(LFE);
    }
    for set in order {
        let e = &state.sets[set];
        let bap = baps(spec, e, (set == CPL).then_some(state.leak), spec.aht[set]);
        if spec.aht[set] {
            // All six blocks' mantissas come in block 0.
            if blk == 0 {
                super::aht::mantissas(w, rng, &bap[e.start..e.end], spec.for_ffmpeg);
            }
            continue;
        }
        for &b in &bap[e.start..e.end] {
            mantissa(w, rng, &mut pending, b);
        }
    }
    pending.iter_mut().for_each(|p| finish(w, p.take()));
}

/// Bits of the asymmetric quantizers by bit allocation pointer (table 6.18).
const BITS: [u32; 16] = [0, 0, 0, 0, 0, 0, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16];

/// Writes one mantissa of `bap` with a random code, grouping as needed.
fn mantissa(w: &mut Writer, rng: &mut Rng, pending: &mut [Option<Pending>; 3], bap: u8) {
    let (slot, levels, size, width) = match bap {
        0 => return,
        1 => (0, 3, 3, 5),
        2 => (1, 5, 3, 7),
        4 => (2, 11, 2, 7),
        3 => return w.put(rng.below(7), 3),
        5 => return w.put(rng.below(15), 4),
        b => {
            let bits = BITS[usize::from(b)];
            return w.put(rng.next() & ((1 << bits) - 1), bits);
        }
    };
    let p = pending[slot].get_or_insert_with(|| {
        let at = w.bits.len();
        w.put(0, width);
        Pending {
            at,
            width,
            levels,
            codes: Vec::new(),
            size,
        }
    });
    p.codes.push(rng.below(levels));
    if p.codes.len() == p.size {
        finish(w, pending[slot].take());
    }
}

/// Writes a group's code in its place, its missing mantissas as the middle level.
fn finish(w: &mut Writer, p: Option<Pending>) {
    let Some(mut p) = p else { return };
    p.codes.resize(p.size, p.levels / 2);
    let code = p.codes.iter().fold(0, |c, &m| c * p.levels + m);
    w.patch(p.at, code, p.width);
}
