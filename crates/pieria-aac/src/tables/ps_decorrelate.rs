//! How parametric stereo decorrelates the mono signal: the all-pass chain of each
//! hybrid band and low subband, the delays above it, and the transient gain. Measured
//! from ffmpeg's decoder by `ps_decorrelate_measure.py`, which wrote this file
//! (`docs/observations/aac-ps-decorrelate.md`).

/// The delay, in slots, before the all-pass links.
pub const PS_DECORRELATE_DELAY: usize = 2;

/// The turn of that delay, in units of -pi per subband of the centre's frequency.
pub const PS_DECORRELATE_TURN: f64 = 0.3899999858;

/// Each all-pass link: its delay in slots, its coefficient in the lowest subband that
/// isn't split (and in every hybrid band), and its turn, in units of -pi per subband
/// of the centre's frequency.
pub static PS_DECORRELATE_LINKS: [(usize, f64, f64); 3] = [
    (3, 0.6514390628, 0.4300000069),
    (4, 0.5647181386, 0.7500000001),
    (5, 0.4895416531, 0.3470000028),
];

/// The share of the links' coefficients lost per subband above the lowest one that
/// isn't split.
pub const PS_DECORRELATE_SLOPE: f64 = 0.0500000009;

/// The last subband the all-pass chain runs in.
pub const PS_DECORRELATE_LAST_ALLPASS: usize = 22;

/// The delay, in slots, of the subbands above the chain, up to `PS_DECORRELATE_SHORT_FROM`.
pub const PS_DECORRELATE_LONG: usize = 14;

/// The first subband with the short delay.
pub const PS_DECORRELATE_SHORT_FROM: usize = 35;

/// The short delay, in slots.
pub const PS_DECORRELATE_SHORT: usize = 1;

/// Each hybrid band's centre in the 10- and 20-band split, in 24ths of a subband, in the split's
/// order.
#[rustfmt::skip]
pub static PS_DECORRELATE_CENTRES_20: [i16; 12] = [3, 9, 15, 21, 21, 15, -9, -3, 42, 30, 54, 66];

/// Each hybrid band's centre in the 34-band split, in 24ths of a subband, in the split's
/// order.
#[rustfmt::skip]
pub static PS_DECORRELATE_CENTRES_34: [i16; 32] = [2, 6, 10, 14, 18, 22, 26, 30, 34, -10, -6, -2, 51, 57, 15, 21, 27, 33, 39, 45, 54, 66, 78, 42, 102, 66, 78, 90, 102, 114, 126, 90];

/// Tap 4 of the 8-band hybrid prototype, which `PS_HYBRID_PROTOTYPES` holds as 0:
/// only bands that pair it with different filters show it.
pub const PS_HYBRID_P8_TAP_4: f64 = 0.0454686673;

/// The transient gain's peak decay per slot, its smoothing, and the ratio of the
/// smoothed peak excess to the smoothed power past which it gains less than 1.
pub const PS_TRANSIENT: (f64, f64, f64) = (0.7659283403, 0.2500000624, 1.4999995652);
