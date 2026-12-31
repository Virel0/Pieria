//! What both processors' quarter-sample filters (`crate::quarter`) share: which samples each tap
//! takes, the line mirrored past its ends.

/// Where each tap's samples are for eight half samples, the first tap's three samples before them:
/// for the first eight of a line, whose start is mirrored.
pub(super) const START: [[u8; 8]; 8] = [
    [2, 1, 0, 0, 1, 2, 3, 4],
    [1, 0, 0, 1, 2, 3, 4, 5],
    [0, 0, 1, 2, 3, 4, 5, 6],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [1, 2, 3, 4, 5, 6, 7, 8],
    [2, 3, 4, 5, 6, 7, 8, 9],
    [3, 4, 5, 6, 7, 8, 9, 10],
    [4, 5, 6, 7, 8, 9, 10, 11],
];

/// For the last eight of sixteen, among the line's samples from its second on.
pub(super) const END: [[u8; 8]; 8] = [
    [4, 5, 6, 7, 8, 9, 10, 11],
    [5, 6, 7, 8, 9, 10, 11, 12],
    [6, 7, 8, 9, 10, 11, 12, 13],
    [7, 8, 9, 10, 11, 12, 13, 14],
    [8, 9, 10, 11, 12, 13, 14, 15],
    [9, 10, 11, 12, 13, 14, 15, 15],
    [10, 11, 12, 13, 14, 15, 15, 14],
    [11, 12, 13, 14, 15, 15, 14, 13],
];

/// For a line of eight, whose ninth sample is held in the sixteenth place.
pub(super) const WHOLE: [[u8; 8]; 8] = [
    [2, 1, 0, 0, 1, 2, 3, 4],
    [1, 0, 0, 1, 2, 3, 4, 5],
    [0, 0, 1, 2, 3, 4, 5, 6],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [1, 2, 3, 4, 5, 6, 7, 15],
    [2, 3, 4, 5, 6, 7, 15, 15],
    [3, 4, 5, 6, 7, 15, 15, 7],
    [4, 5, 6, 7, 15, 15, 7, 6],
];

/// The places of the mirrored lines above and below a block `n` lines high whose own are the ones
/// from the fourth on, one more than it has: each with that of the line it repeats.
#[cfg(target_arch = "aarch64")]
#[inline(always)]
pub(super) fn mirrored(n: usize) -> [(usize, usize); 6] {
    [
        (2, 3),
        (1, 4),
        (0, 5),
        (n + 4, n + 3),
        (n + 5, n + 2),
        (n + 6, n + 1),
    ]
}
