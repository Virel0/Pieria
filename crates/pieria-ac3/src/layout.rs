//! Which channel is which: AC-3's channel order (ETSI TS 102 366, table 4.3), with the LFE
//! channel last when there is one.

use pieria_headers::ac3::location::{C, CS, L, LFE, LS, R, RS};

/// A stream's channels, from its audio coding mode and LFE flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Layout {
    /// The audio coding mode, `acmod`: 0 dual mono, 1 mono, 2 stereo, 3 3/0, 4 2/1, 5 3/1,
    /// 6 2/2, 7 3/2.
    pub acmod: u8,
    /// Whether there is a low-frequency effects channel.
    pub lfe: bool,
}

impl Layout {
    /// The full-bandwidth channels, 1 to 5 (`nfchans`).
    pub fn full_bandwidth(&self) -> usize {
        match self.acmod & 7 {
            1 => 1,
            0 | 2 => 2,
            3 | 4 => 3,
            5 | 6 => 4,
            _ => 5,
        }
    }

    /// How many channels a block holds: the full-bandwidth ones and the LFE channel.
    pub fn channels(&self) -> usize {
        self.full_bandwidth() + usize::from(self.lfe)
    }

    /// Each channel's place, in the order a block holds them, as a `pieria_headers::ac3::location`
    /// bit: the full-bandwidth channels in table 4.3's order, then LFE. Dual mono's two
    /// independent channels are given as left and right, and the single surround of 2/1 and 3/1
    /// as centre surround, as `pieria_headers` does.
    pub fn locations(&self) -> impl Iterator<Item = u16> + use<> {
        let main: &'static [u16] = match self.acmod & 7 {
            1 => &[C],
            0 | 2 => &[L, R],
            3 => &[L, C, R],
            4 => &[L, R, CS],
            5 => &[L, C, R, CS],
            6 => &[L, R, LS, RS],
            _ => &[L, C, R, LS, RS],
        };
        let lfe: &'static [u16] = if self.lfe { &[LFE] } else { &[] };
        main.iter().chain(lfe).copied()
    }

    /// The channels as one `pieria_headers::ac3::location` mask.
    pub fn mask(&self) -> u16 {
        pieria_headers::ac3::locations(self.acmod, self.lfe)
    }
}

#[cfg(test)]
mod tests;
