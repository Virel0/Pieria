//! A frame's time grid in slots, as `docs/observations/aac-sbr-decode.md` measured it: where
//! each envelope and noise envelope starts and ends, and which envelope the pointer marks.

use super::qmf::SLOTS;
use super::{Grid, MAX_ENVELOPES};

/// Slots a step field of `value` spans.
fn step(value: u8) -> usize {
    4 * usize::from(value) + 4
}

/// Where a frame's envelopes and noise envelopes start and end, in slots from the frame's
/// first; the last may reach into the next frame's first six.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Borders {
    envelopes: [usize; MAX_ENVELOPES + 1],
    count: usize,
    noise: [usize; 3],
    noise_count: usize,
    /// The envelope the pointer marks, if any; the frame's envelope count when it marks the
    /// next frame's first.
    pub transient: Option<usize>,
}

impl Borders {
    /// The borders of `grid`. None when they don't rise from start to end, or the pointer is
    /// past the envelope count and one: ffmpeg refuses such a frame. None too for a grid of no
    /// envelopes or more than [`MAX_ENVELOPES`], which the reader never makes.
    pub fn new(grid: &Grid) -> Option<Self> {
        let n = grid.envelopes;
        if !(1..=MAX_ENVELOPES).contains(&n) {
            return None;
        }
        let mut out = Self {
            envelopes: [0; MAX_ENVELOPES + 1],
            count: n,
            noise: [0; 3],
            noise_count: grid.noise_envelopes(),
            transient: None,
        };
        let start = match grid.class {
            0 | 1 => 0,
            _ => 2 * usize::from(grid.start),
        };
        let end = end(grid);
        let borders = out.envelopes.get_mut(..=n)?;
        let steps = grid.steps.get(..grid.step_count)?;
        match grid.class {
            0 => {
                for (e, b) in borders.iter_mut().enumerate() {
                    *b = start + (SLOTS - start) * e / n;
                }
            }
            _ => {
                // Steps from the start run forward; those from the end run back from it, the
                // first next to the end.
                let forward = if grid.class == 1 { 0 } else { grid.from_start };
                let (ahead, behind) = steps.split_at(forward.min(steps.len()));
                let mut at = start;
                for (b, &s) in borders.iter_mut().skip(1).zip(ahead) {
                    at += step(s);
                    *b = at;
                }
                let mut at = end;
                for (b, &s) in borders.iter_mut().rev().zip(behind.iter().chain([&0])) {
                    *b = at;
                    at = at.saturating_sub(step(s));
                }
            }
        }
        if let Some(b) = borders.first_mut() {
            *b = start;
        }
        if !borders.windows(2).all(|w| w.first() < w.last()) {
            return None;
        }
        let pointer = usize::from(grid.pointer);
        let (transient, middle) = marks(grid.class, n, pointer)?;
        out.transient = transient;
        out.noise[0] = start;
        match middle.and_then(|m| out.envelopes.get(..=n)?.get(m)) {
            Some(&m) => {
                out.noise[1] = m;
                out.noise[2] = end;
            }
            None => out.noise[1] = end,
        }
        Some(out)
    }

    /// The envelopes' borders, first start to last end.
    pub fn envelopes(&self) -> &[usize] {
        self.envelopes.get(..=self.count).unwrap_or_default()
    }

    /// The noise envelopes' borders.
    pub fn noise(&self) -> &[usize] {
        self.noise.get(..=self.noise_count).unwrap_or_default()
    }

    /// The first slot.
    pub fn start(&self) -> usize {
        self.envelopes.first().copied().unwrap_or_default()
    }

    /// The slot after the last.
    pub fn end(&self) -> usize {
        self.envelopes().last().copied().unwrap_or(SLOTS)
    }
}

/// Where `grid`'s last envelope ends, as coded: slot 32, or up to six past it in classes 1
/// and 3.
pub fn end(grid: &Grid) -> usize {
    match grid.class {
        0 | 2 => SLOTS,
        _ => SLOTS + 2 * usize::from(grid.end),
    }
}

/// The envelope a frame's pointer marks as a transient (the envelope count for the next
/// frame's first), and the envelope whose start is the middle noise border, for a frame of
/// class `class` and `n` envelopes. None for a pointer past n + 1, which ffmpeg refuses.
fn marks(class: u8, n: usize, pointer: usize) -> Option<(Option<usize>, Option<usize>)> {
    if class == 0 {
        return Some((None, (n > 1).then_some(n / 2)));
    }
    let from_end = (n + 1).checked_sub(pointer)?;
    let (transient, middle) = match (class, pointer) {
        (2, 0) => (None, 1),
        (2, 1) => (None, n.saturating_sub(1)),
        (2, p) => (Some(p - 1), p - 1),
        (_, 0) => (None, n.saturating_sub(1)),
        _ => (Some(from_end), from_end.min(n.saturating_sub(1))),
    };
    Some((transient, (n > 1).then_some(middle)))
}

#[cfg(test)]
mod tests;
