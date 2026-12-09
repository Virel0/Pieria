//! The all-pass chains of a call's slots, eight channels at a time: each channel's state is
//! moved into lanes for the slots and back after them, and each slot runs every lane's chain
//! with the arithmetic `Channel::step` gives one channel, so the compiler can run the lanes
//! side by side in vector registers. The outputs are the same bits.

use super::{Channel, Filter, HISTORY, LINK_HISTORY, LINKS, MAX_BANDS, flush};
use crate::sbr::qmf::{Complex, SLOTS};
use crate::tables::{PS_DECORRELATE_DELAY, PS_DECORRELATE_LINKS};

/// Channels in a block.
const LANES: usize = 8;
/// The most all-pass channels: the 34-band split's 32 hybrid bands and subbands 5 to 22.
const MAX_ALL_PASS: usize = 50;
/// Blocks for that many.
const BLOCKS: usize = MAX_ALL_PASS.div_ceil(LANES);
/// Lanes in all the blocks.
pub(super) const WIDTH: usize = BLOCKS * LANES;

/// One value for each channel of a block.
type Lane = [f32; LANES];

/// A complex value for each channel of a block.
#[derive(Debug, Clone, Copy, Default)]
struct Values {
    re: Lane,
    im: Lane,
}

impl Values {
    /// Lane `lane`'s value.
    fn get(&self, lane: usize) -> Complex {
        Complex {
            re: self.re.get(lane).copied().unwrap_or_default(),
            im: self.im.get(lane).copied().unwrap_or_default(),
        }
    }

    /// Sets lane `lane` to `c`.
    fn set(&mut self, lane: usize, c: Complex) {
        if let (Some(re), Some(im)) = (self.re.get_mut(lane), self.im.get_mut(lane)) {
            (*re, *im) = (c.re, c.im);
        }
    }
}

/// A slot's value in every lane, the first channel's first.
#[derive(Debug, Clone, Copy)]
pub(super) struct Row {
    /// The real parts.
    pub(super) re: [f32; WIDTH],
    /// The imaginary parts.
    pub(super) im: [f32; WIDTH],
}

/// The chains of up to [`LANES`] channels: their coefficients, as [`Filter::AllPass`] holds
/// them, and their state while a call runs.
#[derive(Debug, Clone, Default)]
struct Block {
    first: Values,
    turns: [Values; LINKS],
    coefficients: [Lane; LINKS],
    history: [Values; HISTORY],
    links: [[Values; LINK_HISTORY]; LINKS],
}

/// The all-pass channels' lanes, and each slot's inputs, then outputs, for up to [`SLOTS`]
/// slots. Lanes past the last channel hold 0 throughout: no input, coefficients or state.
#[derive(Debug, Clone)]
pub(super) struct Lanes {
    blocks: [Block; BLOCKS],
    /// The blocks the channels fill.
    used: usize,
    /// Whether the blocks hold the channels' state, as the last call left both.
    pub(super) current: bool,
    /// Each slot's values: the inputs, which [`Lanes::run`] turns into the outputs.
    pub(super) slots: [Row; SLOTS],
    /// Each slot's transient gain in each parameter band.
    pub(super) gains: [[f32; MAX_BANDS]; SLOTS],
}

impl Lanes {
    /// The lanes of `channels`, the all-pass ones: their coefficients, every value 0.
    pub(super) fn new(channels: &[Channel]) -> Self {
        let mut blocks: [Block; BLOCKS] = Default::default();
        for (block, chunk) in blocks.iter_mut().zip(channels.chunks(LANES)) {
            for (lane, c) in chunk.iter().enumerate() {
                let Filter::AllPass(first, links) = c.filter else {
                    continue;
                };
                block.first.set(lane, first);
                let coefficients = block.turns.iter_mut().zip(&mut block.coefficients);
                for ((turn, a), &(q, k)) in coefficients.zip(&links) {
                    turn.set(lane, q);
                    if let Some(a) = a.get_mut(lane) {
                        *a = k;
                    }
                }
            }
        }
        let row = Row {
            re: [0.0; WIDTH],
            im: [0.0; WIDTH],
        };
        Self {
            blocks,
            used: channels.len().div_ceil(LANES).min(BLOCKS),
            current: false,
            slots: [row; SLOTS],
            gains: [[1.0; MAX_BANDS]; SLOTS],
        }
    }

    /// Runs `count` slots of [`Lanes::slots`], the first counted `start` from the stream's
    /// start, on `channels`' state, moved into the lanes first unless they hold it; then each
    /// link's values flushed ([`flush`]) where `last`, the call's last slots, and the state
    /// put back in `channels`.
    #[inline(always)]
    pub(super) fn run(&mut self, channels: &mut [Channel], start: usize, count: usize, last: bool) {
        if !self.current {
            self.load(channels);
        }
        let blocks = self.blocks.get_mut(..self.used).unwrap_or_default();
        for (slot, row) in self.slots.iter_mut().take(count).enumerate() {
            let lanes = row.re.as_chunks_mut().0.iter_mut();
            let lanes = lanes.zip(row.im.as_chunks_mut().0.iter_mut());
            for (block, (re, im)) in blocks.iter_mut().zip(lanes) {
                block.step(re, im, start.wrapping_add(slot));
            }
        }
        if last {
            let links = blocks.iter_mut().flat_map(|b| b.links.iter_mut().flatten());
            for x in links.flat_map(|v| v.re.iter_mut().chain(v.im.iter_mut())) {
                *x = flush(*x);
            }
        }
        self.store(channels);
        self.current = true;
    }

    /// Moves `channels`' state into the lanes.
    #[inline(always)]
    fn load(&mut self, channels: &[Channel]) {
        for (block, chunk) in self.blocks.iter_mut().zip(channels.chunks(LANES)) {
            for (c, lane) in chunk.iter().zip(0..LANES) {
                for (to, from) in block.history.iter_mut().zip(&c.history) {
                    to.set(lane, *from);
                }
                let links = block.links.iter_mut().flatten();
                for (to, from) in links.zip(c.links.iter().flatten()) {
                    to.set(lane, *from);
                }
            }
        }
    }

    /// Copies the lanes' state into `channels`.
    #[inline(always)]
    fn store(&self, channels: &mut [Channel]) {
        for (block, chunk) in self.blocks.iter().zip(channels.chunks_mut(LANES)) {
            for (c, lane) in chunk.iter_mut().zip(0..LANES) {
                for (to, from) in c.history.iter_mut().zip(&block.history) {
                    *to = from.get(lane);
                }
                let links = c.links.iter_mut().flatten();
                for (to, from) in links.zip(block.links.iter().flatten()) {
                    *to = from.get(lane);
                }
            }
        }
    }
}

impl Block {
    /// `Channel::step` for each lane: takes one slot's inputs in `re` and `im` and leaves
    /// its outputs.
    #[inline(always)]
    fn step(&mut self, re: &mut Lane, im: &mut Lane, slot: usize) {
        // As `Channel::step`'s positions: the lengths divide 2^64, so wrapping changes nothing.
        let at = |len: usize, back: usize| slot.wrapping_sub(back) % len;
        if let Some(h) = self.history.get_mut(at(HISTORY, 0)) {
            *h = Values { re: *re, im: *im };
        }
        let past = self
            .history
            .get(at(HISTORY, PS_DECORRELATE_DELAY))
            .copied()
            .unwrap_or_default();
        let mut v = mul(&self.first, &past);
        let links = self
            .links
            .iter_mut()
            .zip(self.turns.iter().zip(&self.coefficients));
        for ((w, (q, a)), &(m, _, _)) in links.zip(&PS_DECORRELATE_LINKS) {
            let old = w.get(at(LINK_HISTORY, m)).copied().unwrap_or_default();
            let back = mul(q, &old);
            let mut now = Values::default();
            let lanes = now.re.iter_mut().zip(now.im.iter_mut()).zip(a);
            let inputs = v.re.iter_mut().zip(v.im.iter_mut());
            for (((nr, ni), a), ((vr, vi), (br, bi))) in
                lanes.zip(inputs.zip(back.re.iter().zip(&back.im)))
            {
                *nr = *vr + a * br;
                *ni = *vi + a * bi;
                *vr = br - a * *nr;
                *vi = bi - a * *ni;
            }
            if let Some(slot) = w.get_mut(at(LINK_HISTORY, 0)) {
                *slot = now;
            }
        }
        (*re, *im) = (v.re, v.im);
    }
}

/// a times b, lane by lane, as `super::mul` for one value.
#[inline(always)]
fn mul(a: &Values, b: &Values) -> Values {
    let mut out = Values::default();
    let lanes = out.re.iter_mut().zip(out.im.iter_mut());
    let a = a.re.iter().zip(&a.im);
    let b = b.re.iter().zip(&b.im);
    for ((re, im), ((ar, ai), (br, bi))) in lanes.zip(a.zip(b)) {
        *re = ar * br - ai * bi;
        *im = ar * bi + ai * br;
    }
    out
}
