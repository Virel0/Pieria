//! WavPack's decorrelation passes (`docs/observations/wavpack-decorrelation.md`): each adds to
//! every residual a weighted prediction, from the channel's own earlier samples (terms 1 to 8,
//! 17 and 18) or, in stereo, from the other channel's (terms -1 to -3), and moves its weight by
//! its delta after every sample by the signs of the prediction and the residual. Arithmetic is
//! 32-bit and wraps, as ffmpeg's decoder's does.

/// The largest weight the cross-channel terms reach: 1.0, as weights count 1024ths.
const CLIP: i32 = 1024;

/// One pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Pass {
    /// The term: 1 to 8, 17, 18, or -1 to -3 (stereo only).
    pub(crate) term: i32,
    /// How far the weights move after each sample.
    pub(crate) delta: i32,
    /// Each channel's weight, 1024 for 1.0.
    pub(crate) weight: [i32; 2],
    /// Each channel's samples before the block: for terms 1 to 8 the term's count, oldest
    /// first; for 17 and 18 the last then the one before; for the negative terms one.
    pub(crate) samples: [[i32; 8]; 2],
}

/// The terms a pass may have.
pub(crate) fn valid(term: i32, stereo: bool) -> bool {
    matches!(term, 1..=8 | 17 | 18) || (stereo && matches!(term, -3..=-1))
}

/// `weight` times `sample`, scaled down by 1024 and rounded, computed whole and wrapped to 32
/// bits, as ffmpeg's decoder gives it for samples and weights of any size (measured with
/// crafted blocks whose samples pass 32 bits).
#[inline(always)]
pub(crate) fn apply(weight: i32, sample: i32) -> i32 {
    ((i64::from(weight) * i64::from(sample) + 512) >> 10) as i32
}

/// Moves `weight` by `delta` towards agreement of `source`'s and `result`'s signs.
/// Without branches on the data: where the signs go is hard to foresee.
#[inline(always)]
fn update(weight: i32, delta: i32, source: i32, result: i32) -> i32 {
    let direction = ((source ^ result) >> 31) | 1;
    let both = -i32::from(source != 0 && result != 0);
    weight.wrapping_add(direction.wrapping_mul(delta) & both)
}

/// [`update`], the weight kept within ±1024.
#[inline(always)]
fn update_clipped(weight: i32, delta: i32, source: i32, result: i32) -> i32 {
    if source == 0 || result == 0 {
        return weight;
    }
    if (source ^ result) < 0 {
        weight.wrapping_sub(delta).max(-CLIP)
    } else {
        weight.wrapping_add(delta).min(CLIP)
    }
}

/// Runs a block's passes, in order, over its residuals in place: interleaved where `stereo`.
/// In stereo, runs of up to five of a channel's own passes go through the block together, a
/// frame at a time: each pass's samples form a chain, each waiting on the one before, and with
/// several passes and both channels in hand the processor works on up to ten chains at once.
pub(crate) fn run(out: &mut [i32], passes: &[Pass], stereo: bool) {
    if !stereo {
        for pass in passes {
            own(out, 1, 0, pass, 0);
        }
        return;
    }
    let mut rest = passes;
    while let Some((first, after)) = rest.split_first() {
        if first.term < 0 {
            cross(out, first);
            rest = after;
            continue;
        }
        // Up to five at a time, as evenly as they split.
        let own = rest.iter().take_while(|p| p.term > 0).count();
        let take = own.div_ceil(own.div_ceil(5).max(1));
        let (group, after) = rest.split_at_checked(take).unwrap_or((rest, &[]));
        first_stage(out, group);
        rest = after;
    }
}

/// One pass over one channel: its history, weight and delta.
#[derive(Clone, Copy)]
struct Lane<H> {
    history: H,
    weight: i32,
    delta: i32,
}

/// One or more passes over one channel, a sample at a time.
trait Stage: Copy {
    /// The next residual through the passes.
    fn step(&mut self, residual: i32) -> i32;
}

impl<H: History> Stage for Lane<H> {
    #[inline(always)]
    fn step(&mut self, residual: i32) -> i32 {
        step(&mut self.history, &mut self.weight, self.delta, residual)
    }
}

impl<A: Stage, B: Stage> Stage for (A, B) {
    #[inline(always)]
    fn step(&mut self, residual: i32) -> i32 {
        let first = self.0.step(residual);
        self.1.step(first)
    }
}

/// `pass` over `channel`, as the block starts it.
fn lane<H: History>(pass: &Pass, channel: usize) -> Lane<H> {
    Lane {
        history: H::new(
            pass.samples.get(channel).copied().unwrap_or_default(),
            pass.term,
        ),
        weight: pass.weight.get(channel).copied().unwrap_or(0),
        delta: pass.delta,
    }
}

/// The first of a group's passes, with its type of history, for both channels; then the next.
/// Each step down is a function of its own, so that each mix of the two types of history is
/// compiled into a loop of its own, five passes at most.
fn first_stage(out: &mut [i32], group: &[Pass]) {
    let Some((p, rest)) = group.split_first() else {
        return;
    };
    match p.term {
        17 | 18 => second_stage(out, lane::<Twin>(p, 0), lane::<Twin>(p, 1), rest),
        _ => second_stage(out, lane::<Ring>(p, 0), lane::<Ring>(p, 1), rest),
    }
}

/// [`first_stage`]'s second pass, if the group has one; and so on to the fifth.
fn second_stage<S: Stage>(out: &mut [i32], a: S, b: S, group: &[Pass]) {
    let Some((p, rest)) = group.split_first() else {
        return pairs(out, a, b);
    };
    match p.term {
        17 | 18 => third_stage(out, (a, lane::<Twin>(p, 0)), (b, lane::<Twin>(p, 1)), rest),
        _ => third_stage(out, (a, lane::<Ring>(p, 0)), (b, lane::<Ring>(p, 1)), rest),
    }
}

/// [`second_stage`] for the third pass.
fn third_stage<S: Stage>(out: &mut [i32], a: S, b: S, group: &[Pass]) {
    let Some((p, rest)) = group.split_first() else {
        return pairs(out, a, b);
    };
    match p.term {
        17 | 18 => fourth_stage(out, (a, lane::<Twin>(p, 0)), (b, lane::<Twin>(p, 1)), rest),
        _ => fourth_stage(out, (a, lane::<Ring>(p, 0)), (b, lane::<Ring>(p, 1)), rest),
    }
}

/// [`second_stage`] for the fourth pass.
fn fourth_stage<S: Stage>(out: &mut [i32], a: S, b: S, group: &[Pass]) {
    let Some((p, rest)) = group.split_first() else {
        return pairs(out, a, b);
    };
    match p.term {
        17 | 18 => fifth_stage(out, (a, lane::<Twin>(p, 0)), (b, lane::<Twin>(p, 1)), rest),
        _ => fifth_stage(out, (a, lane::<Ring>(p, 0)), (b, lane::<Ring>(p, 1)), rest),
    }
}

/// [`second_stage`] for the fifth pass.
fn fifth_stage<S: Stage>(out: &mut [i32], a: S, b: S, group: &[Pass]) {
    let Some(p) = group.first() else {
        return pairs(out, a, b);
    };
    match p.term {
        17 | 18 => pairs(out, (a, lane::<Twin>(p, 0)), (b, lane::<Twin>(p, 1))),
        _ => pairs(out, (a, lane::<Ring>(p, 0)), (b, lane::<Ring>(p, 1))),
    }
}

/// Runs stages over a stereo block's residuals, `a` over the left channel's and `b` over the
/// right's.
fn pairs<S: Stage>(out: &mut [i32], mut a: S, mut b: S) {
    let (pairs, _) = out.as_chunks_mut::<2>();
    for [x, y] in pairs.iter_mut() {
        *x = a.step(*x);
        *y = b.step(*y);
    }
}

/// A channel's earlier samples, as a pass's term predicts from them.
trait History: Copy {
    /// The history before the block: `samples` as [`Pass::samples`] holds a channel's.
    fn new(samples: [i32; 8], term: i32) -> Self;
    /// The prediction for the next sample.
    fn predict(&self) -> i32;
    /// Takes in the next sample.
    fn push(&mut self, sample: i32);
}

/// Term 17: a straight line through the last two samples.
#[derive(Clone, Copy)]
struct Line {
    last: i32,
    before: i32,
}

impl History for Line {
    #[inline(always)]
    fn new([last, before, ..]: [i32; 8], _: i32) -> Self {
        Self { last, before }
    }
    #[inline(always)]
    fn predict(&self) -> i32 {
        self.last.wrapping_mul(2).wrapping_sub(self.before)
    }
    #[inline(always)]
    fn push(&mut self, sample: i32) {
        self.before = self.last;
        self.last = sample;
    }
}

/// Term 18: half again the last sample's step past it.
#[derive(Clone, Copy)]
struct Curve(Line);

impl History for Curve {
    #[inline(always)]
    fn new(samples: [i32; 8], term: i32) -> Self {
        Self(Line::new(samples, term))
    }
    #[inline(always)]
    fn predict(&self) -> i32 {
        self.0.last.wrapping_mul(3).wrapping_sub(self.0.before) >> 1
    }
    #[inline(always)]
    fn push(&mut self, sample: i32) {
        self.0.push(sample);
    }
}

/// Terms 17 and 18 as one type, so that the passes' loops come in fewer kinds: `2·last -
/// before`, and for 18 `last` more, halved.
#[derive(Clone, Copy)]
struct Twin {
    line: Line,
    curve: i32,
    shift: u32,
}

impl History for Twin {
    #[inline(always)]
    fn new(samples: [i32; 8], term: i32) -> Self {
        let curve = term == 18;
        Self {
            line: Line::new(samples, term),
            curve: -i32::from(curve),
            shift: u32::from(curve),
        }
    }
    #[inline(always)]
    fn predict(&self) -> i32 {
        let last = self.line.last;
        last.wrapping_mul(2)
            .wrapping_add(last & self.curve)
            .wrapping_sub(self.line.before)
            >> self.shift
    }
    #[inline(always)]
    fn push(&mut self, sample: i32) {
        self.line.push(sample);
    }
}

/// Terms 1 to 8: the sample that many back, in a ring of 8 read at `m` and written `ahead`
/// (the term) past it.
#[derive(Clone, Copy)]
struct Ring {
    ring: [i32; 8],
    m: usize,
    ahead: usize,
}

impl History for Ring {
    #[inline(always)]
    fn new(ring: [i32; 8], term: i32) -> Self {
        Self {
            ring,
            m: 0,
            ahead: term as usize,
        }
    }
    #[inline(always)]
    fn predict(&self) -> i32 {
        self.ring.get(self.m & 7).copied().unwrap_or(0)
    }
    #[inline(always)]
    fn push(&mut self, sample: i32) {
        if let Some(r) = self.ring.get_mut((self.m + self.ahead) & 7) {
            *r = sample;
        }
        self.m = (self.m + 1) & 7;
    }
}

/// One sample of one channel through a pass: the residual plus the weighted prediction, the
/// weight moved after.
#[inline(always)]
fn step<H: History>(history: &mut H, weight: &mut i32, delta: i32, residual: i32) -> i32 {
    let prediction = history.predict();
    let sample = residual.wrapping_add(apply(*weight, prediction));
    *weight = update(*weight, delta, prediction, residual);
    history.push(sample);
    sample
}

/// Runs a pass over one channel's residuals, in place: `samples` holds every sample of the
/// block, `stride` apart from `first`.
pub(crate) fn own(samples: &mut [i32], stride: usize, first: usize, pass: &Pass, channel: usize) {
    match pass.term {
        17 => own_one::<Line>(samples, stride, first, pass, channel),
        18 => own_one::<Curve>(samples, stride, first, pass, channel),
        1..=8 => own_one::<Ring>(samples, stride, first, pass, channel),
        _ => {}
    }
}

/// [`own`] for a term's history.
fn own_one<H: History>(
    samples: &mut [i32],
    stride: usize,
    first: usize,
    pass: &Pass,
    channel: usize,
) {
    let (Some(&history), Some(&start)) = (pass.samples.get(channel), pass.weight.get(channel))
    else {
        return;
    };
    let mut history = H::new(history, pass.term);
    let mut weight = start;
    for slot in samples.iter_mut().skip(first).step_by(stride.max(1)) {
        *slot = step(&mut history, &mut weight, pass.delta, *slot);
    }
}

/// Runs a cross-channel pass (term -1, -2 or -3) over interleaved stereo residuals, in place.
pub(crate) fn cross(pairs: &mut [i32], pass: &Pass) {
    let delta = pass.delta;
    let [mut weight_a, mut weight_b] = pass.weight;
    let mut sample_a = pass.samples.first().map_or(0, |s| s[0]);
    let mut sample_b = pass.samples.get(1).map_or(0, |s| s[0]);
    let (pairs, _) = pairs.as_chunks_mut::<2>();
    for [a, b] in pairs.iter_mut() {
        let (ra, rb) = (*a, *b);
        match pass.term {
            -1 => {
                let out_a = ra.wrapping_add(apply(weight_a, sample_a));
                weight_a = update_clipped(weight_a, delta, sample_a, ra);
                let out_b = rb.wrapping_add(apply(weight_b, out_a));
                weight_b = update_clipped(weight_b, delta, out_a, rb);
                (*a, *b) = (out_a, out_b);
                sample_a = out_b;
            }
            -2 => {
                let out_b = rb.wrapping_add(apply(weight_b, sample_b));
                weight_b = update_clipped(weight_b, delta, sample_b, rb);
                let out_a = ra.wrapping_add(apply(weight_a, out_b));
                weight_a = update_clipped(weight_a, delta, out_b, ra);
                (*a, *b) = (out_a, out_b);
                sample_b = out_a;
            }
            _ => {
                let out_a = ra.wrapping_add(apply(weight_a, sample_a));
                weight_a = update_clipped(weight_a, delta, sample_a, ra);
                let out_b = rb.wrapping_add(apply(weight_b, sample_b));
                weight_b = update_clipped(weight_b, delta, sample_b, rb);
                (*a, *b) = (out_a, out_b);
                sample_b = out_a;
                sample_a = out_b;
            }
        }
    }
}

mod corrected;
#[cfg(test)]
mod tests;

pub(crate) use corrected::run_corrected;
