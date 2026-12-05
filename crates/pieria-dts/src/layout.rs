//! Which channel is which: the primary channels of each core channel arrangement, `AMODE`
//! (ETSI TS 102 114, table 5-4), and the LFE channel, as `pieria_headers::ac3::location` bits,
//! the same places the AC-3 decoder names.

use pieria_headers::ac3::location::{C, CS, L, LFE, LS, R, RS};

/// A core frame's channels, from its channel arrangement and LFE flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Layout {
    /// The channel arrangement, `AMODE`, 0 to 9: 0 mono, 1 dual mono, 2 stereo, 3 sum and
    /// difference, 4 left and right total, 5 3/0, 6 2/1, 7 3/1, 8 2/2, 9 3/2.
    pub amode: u8,
    /// Whether there is a low-frequency effects channel.
    pub lfe: bool,
}

impl Layout {
    /// The primary channels' places in the order the stream codes them (table 5-4). Dual mono's
    /// two channels are given as left and right, and the single surround of 2/1 and 3/1 as
    /// centre surround, as the AC-3 decoder gives them.
    fn primary(&self) -> &'static [u16] {
        match self.amode {
            0 => &[C],
            1..=4 => &[L, R],
            5 => &[C, L, R],
            6 => &[L, R, CS],
            7 => &[C, L, R, CS],
            8 => &[L, R, LS, RS],
            _ => &[C, L, R, LS, RS],
        }
    }

    /// How many channels the frame decodes to, the LFE channel included.
    pub fn channels(&self) -> usize {
        self.primary().len() + usize::from(self.lfe)
    }

    /// The channels as one `pieria_headers::ac3::location` mask.
    pub fn mask(&self) -> u16 {
        self.primary()
            .iter()
            .fold(if self.lfe { LFE } else { 0 }, |m, p| m | p)
    }

    /// Each channel's place, in the order a decoded frame holds them: by location bit, highest
    /// first, which puts them as AC-3 does: left, centre, right, surrounds, then LFE.
    pub fn locations(&self) -> impl Iterator<Item = u16> + use<> {
        let mask = self.mask();
        (0..16)
            .rev()
            .map(|b| 1u16 << b)
            .filter(move |b| mask & b != 0)
    }

    /// Where each coded channel, in the stream's order with the LFE channel last, goes in the
    /// decoded frame.
    pub(crate) fn slots(&self) -> impl Iterator<Item = usize> + use<> {
        let mask = self.mask();
        let lfe: &'static [u16] = if self.lfe { &[LFE] } else { &[] };
        self.primary()
            .iter()
            .chain(lfe)
            .map(move |&p| (mask & !(p | (p - 1))).count_ones() as usize)
    }
}

#[cfg(test)]
mod tests;
