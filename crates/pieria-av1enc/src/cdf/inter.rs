//! The default CDFs of the syntax elements inter frames add (10.3).
//!
//! Copied from the AV1 specification's text by `tables/extract.py`: run the script rather
//! than edit this file by hand.
//!
//! Source: AOMediaCodec/av1-spec, commit 5e04f3f, (c) 2018 The Alliance for Open Media.

/// `Default_Y_Mode_Cdf[4][14]`, flattened.
pub(crate) const Y_MODE: [u16; 56] = [
    22801, 23489, 24293, 24756, 25601, 26123, 26606, 27418, 27945, 29228, 29685, 30349, 32768, 0,
    18673, 19845, 22631, 23318, 23950, 24649, 25527, 27364, 28152, 29701, 29984, 30852, 32768, 0,
    19770, 20979, 23396, 23939, 24241, 24654, 25136, 27073, 27830, 29360, 29730, 30659, 32768, 0,
    20155, 21301, 22838, 23178, 23261, 23533, 23703, 24804, 25352, 26575, 27016, 28049, 32768, 0,
];

/// `Default_Is_Inter_Cdf[4][3]`, flattened.
pub(crate) const IS_INTER: [u16; 12] = [
    806, 32768, 0, 16662, 32768, 0, 20186, 32768, 0, 26538, 32768, 0,
];
