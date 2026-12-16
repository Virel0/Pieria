//! WavPack's hybrid mode (`docs/observations/wavpack-hybrid.md`): each residual is sent only to
//! within an error limit, which each channel's slow level (a running average of the logarithms
//! of its residuals) and a bitrate set, sample by sample; a correction file sends the rest, and
//! noise shaping, undone here, moved the error between samples.

use std::sync::OnceLock;

use crate::header::flag;
use crate::setup::exp2_entry;

/// Where the slow level's 8 fraction bits round.
const HALF: i32 = 128;
/// The error limit's logarithm is the slow level's, less the bitrate, plus this.
const LIMIT_OFFSET: i32 = 256;

/// `round(256 · log2(1 + i/256))` for `i` from 0 to 256, the fraction of a magnitude's
/// logarithm, measured entry by entry, so computed once here, not stored.
fn log_table() -> &'static [u16; 257] {
    static TABLE: OnceLock<[u16; 257]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0u16; 257];
        for (i, entry) in table.iter_mut().enumerate() {
            *entry = (256.0 * (1.0 + i as f64 / 256.0).log2()).round() as u16;
        }
        table
    })
}

/// The exponent table of `crate::setup::exp2s`, computed once.
fn exp_table() -> &'static [u32; 256] {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (i, entry) in table.iter_mut().enumerate() {
            *entry = exp2_entry(i as u32) | 0x100;
        }
        table
    })
}

/// A logarithm's value, as `crate::setup::exp2s` gives a 16-bit one, for logarithms of any size:
/// negative ones give the negation of their magnitude's, and from a power of 32 up the most
/// negative 32-bit value.
pub(crate) fn exp2(log: i32) -> i32 {
    exp2_with(exp_table(), log)
}

/// [`exp2`] with its table at hand.
#[inline(always)]
fn exp2_with(table: &[u32; 256], log: i32) -> i32 {
    let magnitude = log.unsigned_abs();
    let value = table
        .get((magnitude & 0xFF) as usize)
        .copied()
        .unwrap_or(0x100);
    let power = magnitude >> 8;
    let v = if power <= 9 {
        (value >> (9 - power)) as i32
    } else if power < 32 {
        (value << (power - 9)) as i32
    } else {
        i32::MIN
    };
    if log < 0 { v.wrapping_neg() } else { v }
}

/// A magnitude's logarithm in 256ths: its bit length above, the fraction from the 9 bits below
/// its top bit, after adding the magnitude over 512 to it (observed).
#[cfg(test)]
fn log2(magnitude: u32) -> i32 {
    log2_with(log_table(), magnitude)
}

/// [`log2`] with its table at hand.
#[inline(always)]
fn log2_with(table: &[u16; 257], magnitude: u32) -> i32 {
    let v = u64::from(magnitude) + u64::from(magnitude >> 9);
    let length = 64 - v.leading_zeros();
    // The top 9 bits, shifted up or down to them; `v` is under 2^33, so this doesn't overflow.
    // Without branches on the magnitude, which the data sets: 0 comes out as 0 here too, as
    // its length is 0 and the table's first entry is 0.
    let top = (v << 9) >> length;
    let fraction = table
        .get(top.saturating_sub(256) as usize)
        .copied()
        .unwrap_or(256);
    (length << 8) as i32 + i32::from(fraction)
}

/// The error limits through a block, from its hybrid profile sub-block.
#[derive(Debug, Clone)]
pub(crate) struct Hybrid {
    /// Each channel's slow level: 256 times the running average of its logarithms, in 256ths.
    slow: [i32; 2],
    /// The bitrate in 256ths of a bit, in the top 16 bits, and what each sample adds to it.
    bitrate: [u32; 2],
    step: [u32; 2],
    /// Whether the slow levels set the limits (flag bit 9); without, the bitrate does alone.
    by_level: bool,
    /// Whether the bitrate is balanced between the channels (flag bit 10, stereo).
    balanced: bool,
    channels: usize,
    /// Each channel's error limit for the sample being decoded.
    pub(crate) limit: [u32; 2],
    exp: &'static [u32; 256],
    log: &'static [u16; 257],
}

impl Hybrid {
    /// The state a block's hybrid profile (`data`) starts, for a block with these `flags`
    /// holding `stereo` data: 16-bit words, the slow levels as logarithms where flag bit 9 is
    /// set, then the bitrates, then, optionally, their steps as logarithms, a channel each.
    pub(crate) fn new(data: &[u8], flags: u32, stereo: bool) -> Self {
        let (words, _) = data.as_chunks::<2>();
        let mut words = words.iter().map(|&w| i16::from_le_bytes(w));
        let channels = if stereo { 2 } else { 1 };
        let by_level = flags & flag::HYBRID_BITRATE != 0;
        let mut hybrid = Self {
            slow: [0; 2],
            bitrate: [0; 2],
            step: [0; 2],
            by_level,
            balanced: stereo && by_level && flags & flag::HYBRID_BALANCE != 0,
            channels,
            limit: [0; 2],
            exp: exp_table(),
            log: log_table(),
        };
        if by_level {
            for s in hybrid.slow.iter_mut().take(channels) {
                *s = words.next().map_or(0, |w| exp2(i32::from(w)));
            }
        }
        for b in hybrid.bitrate.iter_mut().take(channels) {
            *b = words.next().map_or(0, |w| u32::from(w as u16) << 16);
        }
        for s in hybrid.step.iter_mut().take(channels) {
            *s = words.next().map_or(0, |w| exp2(i32::from(w)) as u32);
        }
        hybrid
    }

    /// Sets the limits for the next sample of each channel, the bitrates stepping first.
    #[inline]
    pub(crate) fn next_sample(&mut self) {
        let mut rate = [0i32; 2];
        for c in 0..self.channels {
            if let (Some(b), Some(&s), Some(r)) =
                (self.bitrate.get_mut(c), self.step.get(c), rate.get_mut(c))
            {
                *b = b.wrapping_add(s);
                *r = (*b >> 16) as i32;
            }
        }
        let level = self.slow.map(|s| s.wrapping_add(HALF) >> 8);
        if self.balanced {
            let [mut r0, mut r1] = rate;
            let balance = level[1]
                .wrapping_sub(level[0])
                .wrapping_add(r1)
                .wrapping_add(1)
                >> 1;
            if balance > r0 {
                (r0, r1) = (0, r0.wrapping_mul(2));
            } else if balance.wrapping_neg() > r0 {
                (r0, r1) = (r0.wrapping_mul(2), 0);
            } else {
                (r0, r1) = (r0.wrapping_sub(balance), r0.wrapping_add(balance));
            }
            rate = [r0, r1];
        }
        for c in 0..self.channels {
            let (Some(&l), Some(&r), Some(limit)) =
                (level.get(c), rate.get(c), self.limit.get_mut(c))
            else {
                continue;
            };
            let log = if self.by_level {
                l.wrapping_sub(r).wrapping_add(LIMIT_OFFSET)
            } else {
                r
            };
            *limit = if log > 0 {
                exp2_with(self.exp, log).max(0) as u32
            } else {
                0
            };
        }
    }

    /// Takes back the bitrates' step: a sample in a run of zeros doesn't move them.
    #[inline]
    pub(crate) fn zero_run_sample(&mut self) {
        for (b, &s) in self.bitrate.iter_mut().zip(&self.step) {
            *b = b.wrapping_sub(s);
        }
    }

    /// Moves `channel`'s slow level after a residual of `magnitude`.
    #[inline]
    pub(crate) fn heard(&mut self, channel: usize, magnitude: u32) {
        if !self.by_level {
            return;
        }
        if let Some(s) = self.slow.get_mut(channel) {
            *s = s
                .wrapping_sub(s.wrapping_add(HALF) >> 8)
                .wrapping_add(log2_with(self.log, magnitude));
        }
    }
}

#[cfg(test)]
mod tests;
