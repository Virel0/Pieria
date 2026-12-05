//! What a frame's audio blocks carry from one to the next (ETSI TS 102 366, 4.3.3): a block may
//! reuse the exponents, bit allocation, coupling and rematrixing of the one before, but nothing
//! is carried from one frame to the next, so all of it starts afresh at block 0.

use crate::allocation::{BINS, Delta, Params};

/// Exponent sets: the full-bandwidth channels are 0 to 4, then the coupling channel, then LFE.
pub(crate) const SETS: usize = 7;
/// The coupling channel's set.
pub(crate) const CPL: usize = 5;
/// The LFE channel's set.
pub(crate) const LFE: usize = 6;
/// The most full-bandwidth channels.
pub(crate) const MAX_FULL: usize = 5;
/// The most coupling sub-bands (table 6.24).
pub(crate) const SUB_BANDS: usize = 18;

/// One channel's exponents, bit allocation and allocation codes.
#[derive(Debug, Clone)]
pub(crate) struct Set {
    pub(crate) exponents: [u8; BINS],
    pub(crate) bap: [u8; BINS],
    /// The first bin and the bin after the last.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// `fsnroffst` and `fgaincod`, or their coupling and LFE counterparts.
    pub(crate) fine_snr: u8,
    pub(crate) fast_gain: u8,
    pub(crate) delta: Delta,
    /// Whether something the allocation depends on changed since it was computed.
    pub(crate) stale: bool,
}

impl Default for Set {
    fn default() -> Self {
        Self {
            exponents: [0; BINS],
            bap: [0; BINS],
            start: 0,
            end: 0,
            fine_snr: 0,
            fast_gain: 0,
            delta: Delta::default(),
            stale: true,
        }
    }
}

/// Coupling's strategy and coordinates (4.4.3.7 to 4.4.3.18, 6.4).
#[derive(Debug, Clone, Default)]
pub(crate) struct Coupling {
    pub(crate) in_use: bool,
    /// `chincpl` of each full-bandwidth channel.
    pub(crate) channels: [bool; MAX_FULL],
    pub(crate) phase_in_use: bool,
    /// `cplbegf`, and the sub-band after the last, `cplendf` + 3 (at least 1: E-AC-3's
    /// `cplendf` can be as low as −2).
    pub(crate) begin: usize,
    pub(crate) end: usize,
    /// `cplbndstrc` of each sub-band, numbered from the lowest there can be (table E.1.12):
    /// whether it joins the band before.
    pub(crate) structure: [bool; SUB_BANDS],
    /// How many sub-bands, and the band each is in (from `structure`).
    pub(crate) sub_bands: usize,
    pub(crate) band_of: [u8; SUB_BANDS],
    pub(crate) bands: usize,
    /// Each channel's coordinate for each band, the factor of 8 of 6.4.3 included.
    pub(crate) coordinates: [[f32; SUB_BANDS]; MAX_FULL],
    /// `phsflg` of each band.
    pub(crate) phase: [bool; SUB_BANDS],
    /// The fast and slow leak the coupling channel's excitation starts from.
    pub(crate) leak: (i32, i32),
    /// E-AC-3's enhanced coupling (E.2.5): its first bin and the bin after its last, in place
    /// of those `begin` and `end` give.
    pub(crate) enhanced: Option<(usize, usize)>,
}

impl Coupling {
    /// The coupling channel's first bin and the bin after its last.
    pub(crate) fn bins(&self) -> (usize, usize) {
        self.enhanced
            .unwrap_or((37 + 12 * self.begin, 37 + 12 * self.end))
    }

    /// Works out the sub-bands and the band each is in from `begin`, `end` and `structure`.
    pub(crate) fn group_bands(&mut self) {
        self.sub_bands = self.end.saturating_sub(self.begin).min(SUB_BANDS);
        self.bands = 1;
        for sub in 1..self.sub_bands {
            if !self
                .structure
                .get(self.begin + sub)
                .copied()
                .unwrap_or(false)
            {
                self.bands += 1;
            }
            if let Some(b) = self.band_of.get_mut(sub) {
                *b = (self.bands - 1) as u8;
            }
        }
    }
}

/// All a frame's blocks share.
#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    pub(crate) sets: [Set; SETS],
    pub(crate) coupling: Coupling,
    /// `rematflg` of each rematrixing band.
    pub(crate) rematrix: [bool; 4],
    pub(crate) params: Params,
    /// `csnroffst`.
    pub(crate) coarse_snr: u8,
    /// This block's `blksw` and `dithflag` for each full-bandwidth channel.
    pub(crate) short: [bool; MAX_FULL],
    pub(crate) dither: [bool; MAX_FULL],
    /// `dynrng` and `dynrng2`.
    pub(crate) dynrng: [u8; 2],
}
