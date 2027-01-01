//! Speed presets: how much of its search the encoder does, from all of it (preset 0, what
//! earlier versions did) to the least that still holds its quality near (preset 4), then the
//! fast search (preset 5), which decides each block once: of an inter frame from a cheap motion
//! search, of a key frame from the intra mode nearest its source. Each step up to 4 drops the choices that measured the least gain for their time on
//! 1080p clips (`docs/decisions/av1-encoder.md`). A preset changes what is searched, never what is coded
//! from a choice, so every preset's streams decode to the encoder's reconstruction.

/// How hard the encoder searches: 0 (slowest, every choice tried) to 5 (fastest).
/// [`Preset::default`] is the one measured to trade speed and size best.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Preset(u8);

impl Preset {
    /// Every choice tried, as before presets: [`crate::Encoder::new`]'s.
    pub const SLOWEST: Self = Self(0);
    /// The least search.
    pub const FASTEST: Self = Self(5);
    /// The fast search with its choices weighed, for apps that encode as they play: a block
    /// goes without residual where coding it costs more than it gains, not wherever its
    /// prediction looks near enough, which let dark and slowly changing pictures fall apart
    /// (`docs/decisions/av1-encoder.md`). Not a number [`Preset::new`] gives: its streams are
    /// not [`Preset::FASTEST`]'s.
    pub const LIVE: Self = Self(6);

    /// Preset `n`, held to 0 to 5.
    pub fn new(n: u8) -> Self {
        Self(n.min(Self::FASTEST.0))
    }

    /// Its number, 0 to 5.
    pub fn get(self) -> u8 {
        self.0
    }

    /// What the search does at this preset.
    pub(crate) fn effort(self) -> Effort {
        let p = self.0.min(Self::FASTEST.0);
        let at = |table: [usize; 6]| table.get(usize::from(p)).copied().unwrap_or_default();
        Effort {
            intra_modes: at([4, 4, 4, 2, 1, 1]),
            all_kinds: p == 0,
            split_skipped: p < 2,
            intra_in_inter: p < 4,
            near_mvs: at([3, 2, 2, 1, 1, 1]),
            motion_step: if p < 3 { 16 } else { 8 },
            quarter_samples: p < 4,
            deblock_step: if p < 3 { 1 } else { 2 << (p - 3).min(1) },
            cdef_strengths: at([32, 16, 8, 8, 4, 4]),
            cdef_refine: at([2, 2, 1, 1, 0, 0]),
            sgr_sets: at([16, 8, 4, 2, 0, 0]),
            fast: p >= 5,
            wiener_rounds: at([4, 3, 2, 1, 1, 1]),
            live: self == Self::LIVE,
        }
    }
}

impl Default for Preset {
    fn default() -> Self {
        Self(DEFAULT)
    }
}

/// The preset [`Preset::default`] gives: see `docs/decisions/av1-encoder.md` for the
/// measurement that chose it.
const DEFAULT: u8 = 2;

/// What the search tries, as a preset sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Effort {
    /// How many intra modes, best by the sum of absolute differences, are tried in full.
    pub(crate) intra_modes: usize,
    /// Whether every mode is tried with every transform type its size allows; otherwise the
    /// modes (and inter candidates) are tried with the DCT, and the best one alone with the
    /// other types.
    pub(crate) all_kinds: bool,
    /// Whether a square coded whole without coefficients is also tried split.
    pub(crate) split_skipped: bool,
    /// Whether every block of an inter frame is also tried as an intra block; otherwise only
    /// those whose best inter block has a residual.
    pub(crate) intra_in_inter: bool,
    /// The most `NEARMV` stack indices tried, 1 to 3.
    pub(crate) near_mvs: usize,
    /// The first step of the motion search's diamond, in whole samples.
    pub(crate) motion_step: i32,
    /// Whether the motion search refines its vector to quarter samples after half samples.
    pub(crate) quarter_samples: bool,
    /// The last step of the deblocking filter's level search: 1 tries every level near the
    /// best, more stops sooner.
    pub(crate) deblock_step: u8,
    /// How many of CDEF's 32 pairs of strengths are measured, spread over them.
    pub(crate) cdef_strengths: usize,
    /// How many times CDEF's sets are chosen again for the blocks that took them.
    pub(crate) cdef_refine: usize,
    /// How many of the 16 self guided sets are tried, spread over them.
    pub(crate) sgr_sets: usize,
    /// Whether frames are searched the fast way (`search::fast` for inter frames,
    /// `search::key` for key frames) and the deblocking filter's levels follow the quantizer
    /// without a search.
    pub(crate) fast: bool,
    /// How many times the Wiener filter's horizontal and vertical taps are solved in turn.
    pub(crate) wiener_rounds: usize,
    /// Whether the fast search weighs a block's residual before leaving it out
    /// ([`Preset::LIVE`]).
    pub(crate) live: bool,
}

/// How near its source a block's prediction must come for the fast search to settle
/// something about it without coding it both ways: each bound is the divisor of the
/// quantizer's step that the mean absolute difference a sample is held against, so a larger
/// one asks for a nearer prediction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Bounds {
    /// For a 64 × 64 square to be coded whole, without residual.
    pub(crate) whole_64: u64,
    /// For a smaller square to be coded whole without looking at its quarters.
    pub(crate) whole: u64,
    /// How many times wider the bounds are within which a plane goes without its transform
    /// tried (`lean::left`).
    pub(crate) spare: f64,
    /// In a frame between two others: for a search to stop, and for vectors found without a
    /// search to do; and how many steps a sample a block tried again as an intra block is
    /// past.
    pub(crate) enough: u64,
    /// See `enough`.
    pub(crate) early: u64,
    /// See `enough`.
    pub(crate) retry: u64,
}

impl Effort {
    /// The fast search's bounds: the first ones, measured on synthetic clips by bytes at
    /// equal PSNR, or [`Preset::LIVE`]'s, measured on film by bytes at equal VMAF and SSIM
    /// against another encoder (`docs/decisions/av1-encoder.md`).
    pub(crate) fn bounds(&self) -> Bounds {
        match self.live {
            true => Bounds {
                whole_64: 32,
                whole: 1,
                spare: 1.0,
                enough: 16,
                early: 16,
                retry: 1,
            },
            false => Bounds {
                whole_64: 8,
                whole: 8,
                spare: 1.0,
                enough: 16,
                early: 16,
                retry: 1,
            },
        }
    }

    /// [`Effort::bounds`] for a frame between two others that nothing predicts from: what
    /// it leaves out goes no further, so a 64 × 64 square is coded whole within a twelfth
    /// of the step a sample, a plane goes without its transform tried within three times
    /// as much, and a block is tried again as an intra block past three steps.
    pub(crate) fn bounds_between(&self) -> Bounds {
        Bounds {
            whole_64: 12,
            spare: 3.0,
            retry: 3,
            ..self.bounds()
        }
    }

    /// `count` of `0..total`, spread evenly (all of them if `count` is `total`).
    pub(crate) fn spread(count: usize, total: usize) -> impl Iterator<Item = usize> {
        let count = count.min(total);
        (0..count).map(move |i| i * total / count.max(1))
    }

    /// The indices of CDEF's candidate pairs of strengths measured, of the 32 laid out by
    /// primary strength (8) then secondary (0, 1, 2 and 4): every pair, or with fewer, primary
    /// strengths spread over the 8 each with secondary strengths 0 and 2.
    pub(crate) fn cdef_candidates(&self) -> Vec<usize> {
        if self.cdef_strengths >= 32 {
            return (0..32).collect();
        }
        Self::spread(self.cdef_strengths / 2, 8)
            .flat_map(|p| [4 * p, 4 * p + 2])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slowest_preset_searches_as_before() {
        let e = Preset::SLOWEST.effort();
        assert_eq!(
            (e.intra_modes, e.all_kinds, e.split_skipped),
            (4, true, true)
        );
        assert!(e.intra_in_inter);
        assert_eq!((e.near_mvs, e.motion_step), (3, 16));
        assert!(e.quarter_samples && e.deblock_step == 1);
        assert_eq!((e.cdef_strengths, e.cdef_refine), (32, 2));
        assert_eq!((e.sgr_sets, e.wiener_rounds), (16, 4));
        assert_eq!(
            Effort::spread(32, 32).collect::<Vec<_>>(),
            (0..32).collect::<Vec<_>>()
        );
    }

    #[test]
    fn presets_hold_to_their_range_and_search_less_as_they_rise() {
        assert_eq!(Preset::new(200), Preset::FASTEST);
        let all: Vec<Effort> = (0..=4).map(|p| Preset::new(p).effort()).collect();
        for pair in all.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            assert!(b.intra_modes <= a.intra_modes && b.near_mvs <= a.near_mvs);
            assert!(b.cdef_strengths <= a.cdef_strengths && b.sgr_sets <= a.sgr_sets);
            assert!(b.wiener_rounds <= a.wiener_rounds && b.motion_step <= a.motion_step);
            assert!(b.deblock_step >= a.deblock_step && a.quarter_samples >= b.quarter_samples);
        }
        assert_eq!(Effort::spread(4, 16).collect::<Vec<_>>(), [0, 4, 8, 12]);
        assert_eq!(Effort::spread(0, 16).count(), 0);
    }

    #[test]
    fn only_the_fastest_preset_searches_the_fast_way() {
        let fast: Vec<bool> = (0..=5).map(|p| Preset::new(p).effort().fast).collect();
        assert_eq!(fast, [false, false, false, false, false, true]);
        assert_eq!(Preset::FASTEST.get(), 5);
        // Besides, it searches no more than preset 4 does.
        let (a, b) = (Preset::new(4).effort(), Preset::FASTEST.effort());
        assert_eq!(Effort { fast: false, ..b }, a);
    }
}
