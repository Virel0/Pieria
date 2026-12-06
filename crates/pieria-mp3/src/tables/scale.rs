//! MP3's scale factor bands and scale factor layouts, measured from two black-box
//! decoders by `measure_scale.py`, which wrote this file
//! (`docs/observations/mp3-scale.md`). Sample rates go 44.1, 48, 32, 22.05, 24, 16,
//! 11.025, 12 and 8 kHz.

/// Long blocks' band edges by sample rate: band b is lines EDGES[b] to EDGES[b + 1].
#[rustfmt::skip]
pub(crate) static LONG_EDGES: [[u16; 23]; 9] = [
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288, 342, 418, 576],
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 42, 50, 60, 72, 88, 106, 128, 156, 190, 230, 276, 330, 384, 576],
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 54, 66, 82, 102, 126, 156, 194, 240, 296, 364, 448, 550, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 114, 136, 162, 194, 232, 278, 332, 394, 464, 540, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522, 576],
    [0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522, 576],
    [0, 12, 24, 36, 48, 60, 72, 88, 108, 132, 160, 192, 232, 280, 336, 400, 476, 566, 568, 570, 572, 574, 576],
];

/// Where region 0 ends in granules with window switching, by sample rate: start and stop
/// blocks, short blocks, mixed blocks (0: not decoded, the decoders disagree).
#[rustfmt::skip]
pub(crate) static SWITCHED_REGION0: [[u16; 4]; 9] = [
    [36, 36, 36, 36],
    [36, 36, 36, 36],
    [36, 36, 36, 36],
    [54, 54, 36, 36],
    [54, 54, 36, 36],
    [54, 54, 36, 36],
    [54, 54, 36, 36],
    [54, 54, 36, 36],
    [108, 108, 72, 0],
];

/// Short blocks' band widths by sample rate, in each window.
#[rustfmt::skip]
pub(crate) static SHORT_WIDTHS: [[u8; 13]; 9] = [
    [4, 4, 4, 4, 6, 8, 10, 12, 14, 18, 22, 30, 56],
    [4, 4, 4, 4, 6, 6, 10, 12, 14, 16, 20, 26, 66],
    [4, 4, 4, 4, 6, 8, 12, 16, 20, 26, 34, 42, 12],
    [4, 4, 4, 6, 6, 8, 10, 14, 18, 26, 32, 42, 18],
    [4, 4, 4, 6, 8, 10, 12, 14, 18, 24, 32, 44, 12],
    [4, 4, 4, 6, 8, 10, 12, 14, 18, 24, 30, 40, 18],
    [4, 4, 4, 6, 8, 10, 12, 14, 18, 24, 30, 40, 18],
    [4, 4, 4, 6, 8, 10, 12, 14, 18, 24, 30, 40, 18],
    [8, 8, 8, 12, 16, 20, 24, 28, 36, 2, 2, 2, 26],
];

/// MPEG-1's two scale factor lengths by `scalefac_compress`.
pub(crate) static SLEN: [(u8, u8); 16] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (0, 3),
    (3, 0),
    (1, 1),
    (1, 2),
    (1, 3),
    (2, 1),
    (2, 2),
    (2, 3),
    (3, 1),
    (3, 2),
    (3, 3),
    (4, 2),
    (4, 3),
];

/// Which of the two lengths each MPEG-1 long block scale factor takes, in stream order.
#[rustfmt::skip]
pub(crate) static MPEG1_LONG: [u8; 21] = [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2];

/// Which of the two lengths each MPEG-1 short block scale factor takes, in stream order.
#[rustfmt::skip]
pub(crate) static MPEG1_SHORT: [u8; 36] = [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2];

/// Which of the two lengths each MPEG-1 mixed block scale factor takes, in stream order.
#[rustfmt::skip]
pub(crate) static MPEG1_MIXED: [u8; 35] = [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2];

/// What `preflag` adds to each long band's scale factor.
#[rustfmt::skip]
pub(crate) static PRETAB: [u8; 21] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2];

/// The long bands each `scfsi` bit covers: bit i covers SCFSI_BANDS[i] to SCFSI_BANDS[i + 1].
pub(crate) static SCFSI_BANDS: [usize; 5] = [0, 6, 11, 16, 21];
