//! CABAC (ITU-T H.264, 9.3): the arithmetic encoder (9.3.4), its context variables and their
//! initialisation (9.3.1.1). The syntax elements coded through it are [`mb`]'s and
//! [`residual`]'s.

use std::hint::select_unpredictable;

mod init;
mod mb;
mod residual;

pub(crate) use mb::Coder;

/// `rangeTabLPS` (table 9-44) by `pStateIdx` and `qCodIRangeIdx`.
const RANGE_LPS: [[u8; 4]; 64] = [
    [128, 176, 208, 240],
    [128, 167, 197, 227],
    [128, 158, 187, 216],
    [123, 150, 178, 205],
    [116, 142, 169, 195],
    [111, 135, 160, 185],
    [105, 128, 152, 175],
    [100, 122, 144, 166],
    [95, 116, 137, 158],
    [90, 110, 130, 150],
    [85, 104, 123, 142],
    [81, 99, 117, 135],
    [77, 94, 111, 128],
    [73, 89, 105, 122],
    [69, 85, 100, 116],
    [66, 80, 95, 110],
    [62, 76, 90, 104],
    [59, 72, 86, 99],
    [56, 69, 81, 94],
    [53, 65, 77, 89],
    [51, 62, 73, 85],
    [48, 59, 69, 80],
    [46, 56, 66, 76],
    [43, 53, 63, 72],
    [41, 50, 59, 69],
    [39, 48, 56, 65],
    [37, 45, 54, 62],
    [35, 43, 51, 59],
    [33, 41, 48, 56],
    [32, 39, 46, 53],
    [30, 37, 43, 50],
    [29, 35, 41, 48],
    [27, 33, 39, 45],
    [26, 31, 37, 43],
    [24, 30, 35, 41],
    [23, 28, 33, 39],
    [22, 27, 32, 37],
    [21, 26, 30, 35],
    [20, 24, 29, 33],
    [19, 23, 27, 31],
    [18, 22, 26, 30],
    [17, 21, 25, 28],
    [16, 20, 23, 27],
    [15, 19, 22, 25],
    [14, 18, 21, 24],
    [14, 17, 20, 23],
    [13, 16, 19, 22],
    [12, 15, 18, 21],
    [12, 14, 17, 20],
    [11, 14, 16, 19],
    [11, 13, 15, 18],
    [10, 12, 15, 17],
    [10, 12, 14, 16],
    [9, 11, 13, 15],
    [9, 11, 12, 14],
    [8, 10, 12, 14],
    [8, 9, 11, 13],
    [7, 9, 11, 12],
    [7, 9, 10, 12],
    [7, 8, 10, 11],
    [6, 8, 9, 11],
    [6, 7, 9, 10],
    [6, 7, 8, 9],
    [2, 2, 2, 2],
];

/// `transIdxLPS` (table 9-45): the state after a least probable symbol.
const TRANS_LPS: [u8; 64] = [
    0, 0, 1, 2, 2, 4, 4, 5, 6, 7, 8, 9, 9, 11, 11, 12, 13, 13, 15, 15, 16, 16, 18, 18, 19, 19, 21,
    21, 22, 22, 23, 24, 24, 25, 26, 26, 27, 27, 28, 29, 29, 30, 30, 30, 31, 32, 32, 33, 33, 33, 34,
    34, 35, 35, 35, 36, 36, 36, 37, 37, 37, 38, 38, 63,
];

/// A context's state after coding bin 0 and after bin 1, by the state before, `pStateIdx << 1 |
/// valMPS` (9.3.4.2 and table 9-45).
#[allow(
    clippy::indexing_slicing,
    reason = "worked out at compile time, where an index past a table stops the build"
)]
static NEXT: [[u8; 2]; 128] = {
    let mut next = [[0; 2]; 128];
    let mut s = 0;
    while s < 128 {
        let (state, mps) = (s >> 1, s & 1);
        let up = if state < 62 { state + 1 } else { state };
        // The most probable symbol changes over when the least comes in state 0.
        let flipped = if state == 0 { mps ^ 1 } else { mps };
        next[s][mps] = (up << 1 | mps) as u8;
        next[s][mps ^ 1] = TRANS_LPS[state] << 1 | flipped as u8;
        s += 1;
    }
    next
};

/// The contexts frames use.
const CONTEXTS: usize = 460;

/// How many bits past `codILow`'s ten are held before four bytes go out.
const FULL: u32 = 32;

/// What a bin adds to [`State::count`], besides the bits it takes.
const BIN: u64 = 1 << 8;

/// The arithmetic encoder (9.3.4.1 to 9.3.4.5) and its contexts.
#[derive(Debug)]
pub(crate) struct Cabac {
    out: Vec<u8>,
    ctx: [u8; CONTEXTS],
    state: State,
}

/// What the arithmetic encoder goes by, small enough to be kept in registers for a whole block.
///
/// The specification puts out one bit each time it doubles `codIRange`, holding back those a
/// carry could still change. Here `low` keeps every bit not yet given out: `codILow` is its ten
/// lowest, and `held` more lie above them. Four bytes go out when there are enough, and a
/// carry out of them is added to the bytes before, which it can reach but once.
#[derive(Debug, Clone, Copy)]
struct State {
    low: u64,
    range: u32,
    /// In the lowest eight bits, one more than the bits above `codILow`'s ten: 0 before the first
    /// of them, which is never written (9.3.4.1). Above them the bins coded
    /// (`BinCountsInNALunits`): with both in one register, counting the bins costs no time.
    count: u64,
}

/// Before the first bin (9.3.4.1).
const START: State = State {
    low: 0,
    range: 510,
    count: 0,
};

impl State {
    /// The bits above `codILow`'s ten.
    #[inline(always)]
    fn held(&self) -> u32 {
        u32::from(self.count as u8).saturating_sub(1)
    }

    /// Codes `bin` with context `ctx` of `all` (9.3.4.2).
    #[inline(always)]
    fn decision(&mut self, all: &mut [u8; CONTEXTS], out: &mut Vec<u8>, ctx: usize, bin: bool) {
        debug_assert!(ctx < CONTEXTS, "a context past the frame contexts: {ctx}");
        let Some(state) = all.get_mut(ctx) else {
            return;
        };
        let s = usize::from(*state & 127);
        let lps = RANGE_LPS
            .get(s >> 1)
            .and_then(|row| row.get((self.range >> 6 & 3) as usize))
            .map_or(2, |&r| u32::from(r));
        let most = self.range - lps;
        let least = bin != (s & 1 == 1);
        self.low += u64::from(select_unpredictable(least, most, 0));
        self.range = select_unpredictable(least, lps, most);
        let [zero, one] = NEXT.get(s).copied().unwrap_or([0; 2]);
        *state = select_unpredictable(bin, one, zero);
        self.renormalise(out);
    }

    /// Codes the `n` lowest bits of `bins`, at most 16, highest first, each as likely as not
    /// (9.3.4.4).
    #[inline(always)]
    fn bypass(&mut self, out: &mut Vec<u8>, n: u32, bins: u32) {
        // Bin by bin, `low` doubles and takes `codIRange` for a 1.
        self.low = (self.low << n) + u64::from(self.range) * u64::from(bins);
        self.count += u64::from(n) * (BIN + 1);
        self.settle(out);
    }

    /// Codes the bin before termination (9.3.4.5).
    fn terminate(&mut self, out: &mut Vec<u8>, end: bool) {
        self.range -= 2;
        if end {
            self.low += u64::from(self.range);
            self.range = 2;
        }
        self.renormalise(out);
    }

    /// Doubles `codIRange` until it is at least 256 (9.3.4.2.1).
    #[inline(always)]
    fn renormalise(&mut self, out: &mut Vec<u8>) {
        let shift = self.range.leading_zeros().wrapping_sub(23) & 7;
        self.range <<= shift;
        self.low <<= shift;
        self.count += BIN + u64::from(shift);
        self.settle(out);
    }

    /// Gives out four bytes if there are enough bits: at most 47 are held before, as no call
    /// adds more than 16.
    #[inline(always)]
    fn settle(&mut self, out: &mut Vec<u8>) {
        if u32::from(self.count as u8) <= FULL {
            return;
        }
        self.count -= u64::from(FULL);
        let below = 10 + self.held();
        let word = self.low >> below;
        self.low &= (1 << below) - 1;
        give(out, word);
    }

    /// `EncodeFlush` (9.3.4.5), after a terminating bin of 1: `codILow`'s two bits after the
    /// next, the last of them a one, which is `rbsp_stop_one_bit` at the end of a slice; then
    /// zeros to the end of the byte.
    fn flush(mut self, out: &mut Vec<u8>) {
        // The bits that go out end at bit 7 of `codILow`.
        self.low = (self.low >> 7 | 1) << 7;
        self.low <<= 3;
        self.count += 3;
        self.settle(out);
        let rest = self.held().min(FULL);
        let bytes = rest.div_ceil(8);
        // The bits held, less `codILow`'s ten, moved up to the start of a word.
        let word = (self.low >> 10) << (FULL - rest);
        if word >> 32 != 0 {
            carry(out);
        }
        let word = (word as u32).to_be_bytes();
        out.extend_from_slice(word.get(..bytes as usize).unwrap_or_default());
    }
}

/// Adds four bytes to `out`, and one to the number it makes before if `word` is longer.
#[inline(never)]
fn give(out: &mut Vec<u8>, word: u64) {
    if word >> 32 != 0 {
        carry(out);
    }
    out.extend_from_slice(&(word as u32).to_be_bytes());
}

/// Adds one to the number the bytes given out make.
#[cold]
fn carry(out: &mut [u8]) {
    for byte in out.iter_mut().rev() {
        *byte = byte.wrapping_add(1);
        if *byte != 0 {
            return;
        }
    }
}

impl Cabac {
    /// An encoder adding a slice's data to `out`, its contexts initialised (9.3.1.1) for an I
    /// slice, or a P or B slice, at `qp`.
    pub(crate) fn new(out: Vec<u8>, intra: bool, qp: u8) -> Self {
        let table = if intra { &init::INIT_I } else { &init::INIT_P0 };
        let mut ctx = [0u8; CONTEXTS];
        for (c, &(m, n)) in ctx.iter_mut().zip(table) {
            let pre = (((i32::from(m) * i32::from(qp)) >> 4) + i32::from(n)).clamp(1, 126);
            *c = if pre <= 63 {
                ((63 - pre) << 1) as u8
            } else {
                (((pre - 64) << 1) | 1) as u8
            };
        }
        Self {
            out,
            ctx,
            state: START,
        }
    }

    /// Codes `bin` with context `ctx` (9.3.4.2).
    #[inline(always)]
    pub(crate) fn decision(&mut self, ctx: usize, bin: bool) {
        self.state.decision(&mut self.ctx, &mut self.out, ctx, bin);
    }

    /// Codes the `n` lowest bits of `bins`, at most 16, highest first, each as likely as not
    /// (9.3.4.4).
    #[inline(always)]
    pub(crate) fn bypass(&mut self, n: u32, bins: u32) {
        self.state.bypass(&mut self.out, n, bins);
    }

    /// Codes the bin before termination (9.3.4.5), which ends the slice or comes before an
    /// I_PCM macroblock's samples if it is 1: then [`Cabac::raw`] or [`Cabac::finish`] is next.
    pub(crate) fn terminate(&mut self, end: bool) {
        self.state.terminate(&mut self.out, end);
    }

    /// Writes `samples` as they are, between two runs of the arithmetic encoder (7.3.5, for
    /// I_PCM): its terminating bin is coded.
    pub(crate) fn raw(&mut self, samples: impl Iterator<Item = u8>) {
        self.state.flush(&mut self.out);
        self.out.extend(samples);
        self.state = State {
            count: self.state.count & !(BIN - 1),
            ..START
        };
    }

    /// The slice's data, its terminating bin coded, and how many bins it holds.
    pub(crate) fn finish(mut self) -> (Vec<u8>, u64) {
        self.state.flush(&mut self.out);
        (self.out, self.state.count / BIN)
    }

    /// How many bits have been coded.
    #[cfg(any(test, debug_assertions))]
    pub(crate) fn bits(&self) -> usize {
        (self.out.len() * 8 + usize::from(self.state.count as u8)).saturating_sub(1)
    }
}

#[cfg(test)]
mod tests;
