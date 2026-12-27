//! A channel carries its history across codec frames. Nothing reaches across a seek.
use super::{Evidence, Kind, repeats::Repeats};

/// Per-channel sample history for a continuous passage.
#[derive(Default)]
pub(super) struct Channel {
    last: Option<f32>,
    stable: u8,
    pending: Option<Jump>,
    peak: Option<Run>,
    dropout: Dropout,
    repeats: Repeats,
}

// Count samples directly. Rounded timestamps at packet boundaries should not
// turn two consecutive samples into a sustained peak.
struct Run {
    start: u64,
    len: u64,
}

impl Run {
    fn push(run: &mut Option<Self>, at: u64) {
        run.get_or_insert(Self { start: at, len: 0 }).len += 1;
    }
}

struct Jump {
    start: u64,
    before: f32,
    remaining: u8,
}

// Lossy compression can smear the edges of a cut by a few milliseconds.
// Require a sustained digital mute inside the cut, bracketed by louder samples.
#[derive(Default)]
struct Dropout {
    loud: Option<u64>,
    quiet: Option<Run>,
    waiting: Option<(u64, u64)>,
}

impl Dropout {
    fn push(&mut self, magnitude: f32, at: u64, rate: u32) -> Option<(u64, u64)> {
        let rate = u64::from(rate);
        let nearby = |earlier: u64| at.abs_diff(earlier) * 1000 <= 5 * rate;
        if magnitude <= 0.0001 {
            if self.quiet.is_some() || self.loud.is_some_and(nearby) {
                Run::push(&mut self.quiet, at);
            }
            return None;
        }
        if let Some(run) = self.quiet.take()
            && (2 * rate..=200 * rate).contains(&(run.len * 1000))
        {
            self.waiting = Some((run.start, run.start + run.len));
        }
        if magnitude >= 0.05 {
            self.loud = Some(at);
            return self.waiting.take().filter(|&(_, end)| nearby(end));
        }
        None
    }
}

impl Channel {
    /// Inspect a decoded sample at its position on the file timeline.
    pub(super) fn push(
        &mut self,
        sample: f32,
        at: u64,
        rate: u32,
        index: usize,
        out: &mut Evidence,
    ) {
        // A sustained endpoint on the same side. Floats can exceed 1 without
        // clipping in the file, so report a warning about scale only.
        let near = sample.abs() >= 0.999_96;
        if !near
            || self
                .last
                .is_some_and(|v| v.is_sign_negative() != sample.is_sign_negative())
        {
            self.finish(rate, index, out);
        }
        if near {
            Run::push(&mut self.peak, at);
        }
        if let Some((start, end)) = self.dropout.push(sample.abs(), at, rate) {
            out.flag(rate, Some(index), Kind::Dropout, start, end);
        }
        if let Some(last) = self.last {
            // Suppress loud but continuously changing material. A jump is
            // isolated only when both sides have several small differences.
            let change = (sample - last).abs();
            if let Some(mut jump) = self.pending.take()
                && (change <= 0.02 || (jump.remaining == 4 && (sample - jump.before).abs() <= 0.02))
            {
                jump.remaining = jump.remaining.saturating_sub(1);
                if jump.remaining == 0 {
                    out.flag(rate, Some(index), Kind::Jump, jump.start, jump.start + 1);
                } else {
                    self.pending = Some(jump);
                }
            }
            if change >= 0.4 && self.stable >= 4 {
                self.pending = Some(Jump {
                    start: at,
                    before: last,
                    remaining: 4,
                });
            }
            self.stable = if change <= 0.02 {
                self.stable.saturating_add(1)
            } else {
                0
            };
        }
        if let Some(start) = self.repeats.push(sample, at) {
            out.flag(rate, Some(index), Kind::RepeatedAudio, start, at + 1);
        }
        self.last = Some(sample);
    }

    /// Close any peak at the end of the passage or before a new run.
    pub(super) fn finish(&mut self, rate: u32, index: usize, out: &mut Evidence) {
        if let Some(run) = self.peak.take()
            && run.len >= 4
        {
            out.flag(
                rate,
                Some(index),
                Kind::NearFullScale,
                run.start,
                run.start + run.len,
            );
        }
    }
}
