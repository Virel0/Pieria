//! The specification's tables: the short ones here, the long ones copied from its text.

mod coefs;
mod modes;

pub(crate) use coefs::{COEF_UPDATE_PROBS, DEFAULT_COEF_PROBS};
pub(crate) use modes::{AC_STEPS, DC_STEPS, KEY_SUBMODE_PROBS};

/// Where each coefficient read is in its block, a row after another: the zig-zag order.
pub(crate) static ZIGZAG: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

/// The band of each coefficient (13.3).
pub(crate) static BANDS: [u8; 16] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7];

/// The bits of each class of large coefficients: the smallest of the class, and how likely each
/// bit of what is added to it is 0 (13.2).
pub(crate) static CLASSES: [(i32, &[u8]); 6] = [
    (5, &[159]),
    (7, &[165, 145]),
    (11, &[173, 148, 140]),
    (19, &[176, 155, 140, 135]),
    (35, &[180, 157, 141, 134, 130]),
    (67, &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129]),
];

/// The modes a macroblock's luma or chroma is predicted in from the samples around it (8.2).
pub(crate) mod intra {
    pub(crate) const DC: u8 = 0;
    pub(crate) const V: u8 = 1;
    pub(crate) const H: u8 = 2;
    pub(crate) const TM: u8 = 3;
    /// Each subblock of the luma in a mode of its own.
    pub(crate) const B: u8 = 4;
}

/// The modes of a subblock (11.2).
pub(crate) mod sub {
    pub(crate) const DC: u8 = 0;
    pub(crate) const TM: u8 = 1;
    pub(crate) const VE: u8 = 2;
    pub(crate) const HE: u8 = 3;
    pub(crate) const LD: u8 = 4;
    pub(crate) const RD: u8 = 5;
    pub(crate) const VR: u8 = 6;
    pub(crate) const VL: u8 = 7;
    pub(crate) const HD: u8 = 8;
    pub(crate) const HU: u8 = 9;
}

/// Trees, as [`Bits::tree`](crate::boolean::Bits::tree) walks them: the luma modes of key frames
/// and of others, the chroma modes, the subblocks' and the segments.
pub(crate) static KEY_Y_TREE: [i8; 8] = [-4, 2, 4, 6, 0, -1, -2, -3];
pub(crate) static Y_TREE: [i8; 8] = [0, 2, 4, 6, -1, -2, -3, -4];
pub(crate) static UV_TREE: [i8; 6] = [0, 2, -1, 4, -2, -3];
pub(crate) static SUBMODE_TREE: [i8; 18] = [
    0, 2, -1, 4, -2, 6, 8, 12, -3, 10, -5, -6, -4, 14, -7, 16, -8, -9,
];
pub(crate) static SEGMENT_TREE: [i8; 6] = [2, 4, 0, -1, -2, -3];

/// The fixed probabilities of a key frame's modes, and those the others' start from (11.2, 11.4,
/// 16.1).
pub(crate) static KEY_Y_PROBS: [u8; 4] = [145, 156, 163, 128];
pub(crate) static KEY_UV_PROBS: [u8; 3] = [142, 114, 183];
pub(crate) static DEFAULT_Y_PROBS: [u8; 4] = [112, 86, 140, 37];
pub(crate) static DEFAULT_UV_PROBS: [u8; 3] = [162, 101, 204];
pub(crate) static SUBMODE_PROBS: [u8; 9] = [120, 90, 79, 133, 87, 85, 80, 111, 151];

/// How a macroblock's motion vectors are given (16.2), in the order of the tree's leaves here.
pub(crate) mod motion {
    pub(crate) const ZERO: u8 = 0;
    pub(crate) const NEAREST: u8 = 1;
    pub(crate) const NEAR: u8 = 2;
    pub(crate) const NEW: u8 = 3;
    pub(crate) const SPLIT: u8 = 4;
}
pub(crate) static MOTION_TREE: [i8; 8] = [0, 2, -1, 4, -2, 6, -3, -4];

/// The probabilities of [`MOTION_TREE`] by how often each kind of vector was found nearby (16.3).
pub(crate) static MOTION_PROBS: [[u8; 4]; 6] = [
    [7, 1, 1, 143],
    [14, 18, 14, 107],
    [135, 64, 57, 68],
    [60, 56, 128, 65],
    [159, 134, 128, 34],
    [234, 188, 128, 28],
];

/// How a macroblock is split (16.4): sixteen subblocks, quarters, top and bottom, left and right.
pub(crate) static SPLIT_TREE: [i8; 6] = [-3, 2, -2, 4, 0, -1];
pub(crate) static SPLIT_PROBS: [u8; 3] = [110, 111, 150];
/// The part each subblock is in, and how many parts there are, by the tree's leaves.
pub(crate) static SPLITS: [([u8; 16], u8); 4] = [
    ([0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1], 2),
    ([0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1], 2),
    ([0, 0, 1, 1, 0, 0, 1, 1, 2, 2, 3, 3, 2, 2, 3, 3], 4),
    ([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], 16),
];

/// How a part's vector is given (16.4): the left subblock's, the one's above, none, or a new one.
pub(crate) mod part {
    pub(crate) const LEFT: u8 = 0;
    pub(crate) const ABOVE: u8 = 1;
    pub(crate) const ZERO: u8 = 2;
}
pub(crate) static PART_TREE: [i8; 6] = [0, 2, -1, 4, -2, -3];
/// The probabilities of [`PART_TREE`]: where the vectors left and above differ and neither is 0,
/// where the left one is 0, where the one above is, where they are the same, and where both are 0.
pub(crate) static PART_PROBS: [[u8; 3]; 5] = [
    [147, 136, 18],
    [106, 145, 1],
    [179, 121, 1],
    [223, 1, 34],
    [208, 1, 1],
];

/// The probabilities a part of a motion vector is read with (17.1): whether it is long, its sign, the
/// tree of short ones, and the bits of long ones.
pub(crate) type MvProbs = [u8; 19];
/// The tree of short parts of a motion vector.
pub(crate) static SHORT_MV_TREE: [i8; 14] = [2, 8, 4, 6, 0, -1, -2, -3, 10, 12, -4, -5, -6, -7];
/// How likely each probability is kept (17.2), and what a key frame sets them to: down, then
/// across.
pub(crate) static MV_UPDATE_PROBS: [MvProbs; 2] = [
    [
        237, 246, 253, 253, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 250, 250, 252, 254,
        254,
    ],
    [
        231, 243, 245, 253, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 251, 251, 254, 254,
        254,
    ],
];
pub(crate) static DEFAULT_MV_PROBS: [MvProbs; 2] = [
    [
        162, 128, 225, 146, 172, 147, 214, 39, 156, 128, 129, 132, 75, 145, 178, 206, 239, 254, 254,
    ],
    [
        164, 128, 204, 170, 119, 235, 140, 230, 228, 128, 130, 130, 74, 148, 180, 203, 236, 254,
        254,
    ],
];

/// The interpolation filters by eighths of a sample (18.3): six samples' weights, in 128ths.
pub(crate) static SIX_TAPS: [[i16; 6]; 8] = [
    [0, 0, 128, 0, 0, 0],
    [0, -6, 123, 12, -1, 0],
    [2, -11, 108, 36, -8, 1],
    [0, -9, 93, 50, -6, 0],
    [3, -16, 77, 77, -16, 3],
    [0, -6, 50, 93, -9, 0],
    [1, -8, 36, 108, -11, 2],
    [0, -1, 12, 123, -6, 0],
];
pub(crate) static TWO_TAPS: [[i16; 6]; 8] = [
    [0, 0, 128, 0, 0, 0],
    [0, 0, 112, 16, 0, 0],
    [0, 0, 96, 32, 0, 0],
    [0, 0, 80, 48, 0, 0],
    [0, 0, 64, 64, 0, 0],
    [0, 0, 48, 80, 0, 0],
    [0, 0, 32, 96, 0, 0],
    [0, 0, 16, 112, 0, 0],
];
