//! The tables AAC's format fixes, as `tables/measure.py` measured them and wrote them: the
//! Huffman code books, the scale factor bands of each sample rate, the bands temporal noise
//! shaping (TNS) reaches, TNS's coefficients, and the windows' parameters; and, as
//! `tables/sbr_measure.py` measured them, SBR's code books for envelope levels and balances and for noise floors;
//! and, as `tables/sbr_freq_measure.py` measured them, where SBR's bands start and stop and the
//! constants of the rules that place them; and, as `tables/sbr_qmf_measure.py` measured it, the
//! window of SBR's filter banks; and, as `tables/sbr_patch_measure.py` measured them, the
//! constants of the rule that copies the core's subbands up; and, as
//! `tables/sbr_adjust_measure.py` measured them, the constants that turn envelopes into gains;
//! and, as `tables/sbr_floor_measure.py` measured them, SBR's noise table and the constants of
//! its level; and, as `tables/sbr_layout_measure.py` measured it, the code book of a coupled
//! pair's noise floor balances across time; and, as `tables/sbr_invf_measure.py` measured them,
//! the constants of inverse filtering's chirp factors; and, as `tables/ps_books_measure.py`
//! measured them, parametric stereo's code books; and, as `tables/ps_hybrid_measure.py`
//! measured them, how parametric stereo splits the lowest subbands; and, as
//! `tables/ps_decorrelate_measure.py` measured them, how it decorrelates them; and, as
//! `tables/ps_mix_measure.py` measured them, how it mixes the two channels. Nothing here was typed from the standard
//! or from another decoder (`docs/observations/aac-tables.md`, `docs/observations/aac-sbr-tables.md`,
//! `docs/observations/aac-sbr-bands.md`, `docs/observations/aac-sbr-qmf.md`,
//! `docs/observations/aac-sbr-patches.md`, `docs/observations/aac-sbr-adjust.md`,
//! `docs/observations/aac-sbr-noise.md`, `docs/observations/aac-sbr-syntax.md`,
//! `docs/observations/aac-sbr-invf.md`, `docs/observations/aac-ps-syntax.md`,
//! `docs/observations/aac-ps-hybrid.md`, `docs/observations/aac-ps-decorrelate.md`).
//!
//! The constants measure.py checked rather than tabled are here too, as the forms they take.

mod bands;
mod books;
mod ps_books;
mod ps_decorrelate;
mod ps_hybrid;
mod ps_mix;
mod sbr_adjust;
mod sbr_books;
mod sbr_floor;
mod sbr_frequencies;
mod sbr_invf;
mod sbr_noise_balance;
mod sbr_patches;
mod sbr_qmf;
mod tools;

pub use bands::{LONG, SHORT, TNS_LONG, TNS_SHORT};
pub use books::{
    BOOK_1, BOOK_2, BOOK_3, BOOK_4, BOOK_5, BOOK_6, BOOK_7, BOOK_8, BOOK_9, BOOK_10, BOOK_11,
    SCALE_FACTORS,
};
pub use ps_books::{
    PS_ICC_FREQUENCY, PS_ICC_TIME, PS_IID_COARSE_FREQUENCY, PS_IID_COARSE_TIME,
    PS_IID_FINE_FREQUENCY, PS_IID_FINE_TIME, PS_IPD_FREQUENCY, PS_IPD_TIME, PS_OPD_FREQUENCY,
    PS_OPD_TIME,
};
pub use ps_decorrelate::{
    PS_DECORRELATE_CENTRES_20, PS_DECORRELATE_CENTRES_34, PS_DECORRELATE_DELAY,
    PS_DECORRELATE_LAST_ALLPASS, PS_DECORRELATE_LINKS, PS_DECORRELATE_LONG, PS_DECORRELATE_SHORT,
    PS_DECORRELATE_SHORT_FROM, PS_DECORRELATE_SLOPE, PS_DECORRELATE_TURN, PS_HYBRID_P8_TAP_4,
    PS_TRANSIENT,
};
pub use ps_hybrid::{
    PS_HYBRID_BANDS_10, PS_HYBRID_BANDS_20, PS_HYBRID_BANDS_34, PS_HYBRID_PROTOTYPES,
    PS_HYBRID_SPLIT_20, PS_HYBRID_SPLIT_34, PS_SUBBAND_BANDS_10, PS_SUBBAND_BANDS_20,
    PS_SUBBAND_BANDS_34,
};
pub use ps_mix::{
    PS_MIX_COARSE, PS_MIX_CONJUGATE_20, PS_MIX_CONJUGATE_34, PS_MIX_FINE, PS_MIX_SMOOTHING,
    PS_MIX_TO_20, PS_MIX_TO_34,
};
pub use sbr_adjust::{
    SBR_ENVELOPE_SHIFT, SBR_LIMITER_BOOST, SBR_LIMITER_OCTAVES, SBR_LIMITS, SBR_SMOOTHING,
};
pub use sbr_books::{
    BALANCE_1_5_FREQUENCY, BALANCE_1_5_TIME, BALANCE_3_FREQUENCY, BALANCE_3_TIME,
    ENVELOPE_1_5_FREQUENCY, ENVELOPE_1_5_TIME, ENVELOPE_3_FREQUENCY, ENVELOPE_3_TIME,
    NOISE_FREQUENCY, NOISE_FREQUENCY_UNREAD, NOISE_TIME, NOISE_TIME_UNREAD,
};
pub use sbr_floor::{SBR_ENERGY_FLOOR, SBR_NOISE, SBR_NOISE_FLOOR_OFFSET};
pub use sbr_frequencies::{
    SBR_ALTER_WARP, SBR_BANDS_PER_OCTAVE, SBR_MAX_FIRST, SBR_MAX_SUBBANDS,
    SBR_NOISE_BANDS_PER_OCTAVE, SBR_START, SBR_STOP, SBR_TWO_REGIONS,
};
pub use sbr_invf::{SBR_CHIRP_FALLING, SBR_CHIRP_FLOOR, SBR_CHIRP_RISING, SBR_CHIRP_TARGETS};
pub use sbr_noise_balance::NOISE_BALANCE_TIME;
pub use sbr_patches::{SBR_MAX_PATCHES, SBR_PATCH_GOAL};
pub use sbr_qmf::{
    SBR_QMF_ANALYSIS_LAG, SBR_QMF_ANALYSIS_OFFSET, SBR_QMF_ANALYSIS_PHASE, SBR_QMF_ANALYSIS_SIGN,
    SBR_QMF_SYNTHESIS_PHASE, SBR_QMF_WINDOW,
};
pub use tools::{KBD_ALPHA, TNS_3, TNS_4};

/// The scale factor at which a quantized 1 decodes as a line of 1.0 in a long window, the
/// transform unscaled and full scale at 1; each step of 1 multiplies by 2^(1/4), and a quantized
/// value q gives |q|^(4/3) times that, with q's sign.
pub const UNIT_SCALE_FACTOR: i32 = 200;

/// How much larger a short window's lines are than a long window's, for the same quantized
/// value and scale factor.
pub const SHORT_GAIN: f32 = 8.0;

/// The largest escape in book 11: N ones before the zero, then N + 4 bits; a run of nine ones
/// is refused by both decoders.
pub const MAX_ESCAPE_ONES: u32 = 8;

#[cfg(test)]
mod tests;
