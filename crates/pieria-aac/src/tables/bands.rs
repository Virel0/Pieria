//! AAC's scale factor bands by sample rate, and the bands TNS reaches; at 7350 Hz, which
//! AudioToolbox refuses, from ffmpeg's decoder alone.
//! Measured from ffmpeg's and Apple's AudioToolbox decoders by `measure.py`, which wrote this
//! file (`docs/observations/aac-tables.md`).

/// Long-window band edges at 96000, 88200 Hz: 41 bands of 1024 lines.
#[rustfmt::skip]
static LONG_0: [u16; 42] = [
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64,
    72, 80, 88, 96, 108, 120, 132, 144, 156, 172, 188, 212, 240, 276, 320, 384,
    448, 512, 576, 640, 704, 768, 832, 896, 960, 1024,
];

/// Long-window band edges at 64000 Hz: 47 bands of 1024 lines.
#[rustfmt::skip]
static LONG_1: [u16; 48] = [
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64,
    72, 80, 88, 100, 112, 124, 140, 156, 172, 192, 216, 240, 268, 304, 344, 384,
    424, 464, 504, 544, 584, 624, 664, 704, 744, 784, 824, 864, 904, 944, 984, 1024,
];

/// Long-window band edges at 48000, 44100 Hz: 49 bands of 1024 lines.
#[rustfmt::skip]
static LONG_2: [u16; 50] = [
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80,
    88, 96, 108, 120, 132, 144, 160, 176, 196, 216, 240, 264, 292, 320, 352, 384,
    416, 448, 480, 512, 544, 576, 608, 640, 672, 704, 736, 768, 800, 832, 864, 896,
    928, 1024,
];

/// Long-window band edges at 32000 Hz: 51 bands of 1024 lines.
#[rustfmt::skip]
static LONG_3: [u16; 52] = [
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80,
    88, 96, 108, 120, 132, 144, 160, 176, 196, 216, 240, 264, 292, 320, 352, 384,
    416, 448, 480, 512, 544, 576, 608, 640, 672, 704, 736, 768, 800, 832, 864, 896,
    928, 960, 992, 1024,
];

/// Long-window band edges at 24000, 22050 Hz: 47 bands of 1024 lines.
#[rustfmt::skip]
static LONG_4: [u16; 48] = [
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 52, 60, 68, 76,
    84, 92, 100, 108, 116, 124, 136, 148, 160, 172, 188, 204, 220, 240, 260, 284,
    308, 336, 364, 396, 432, 468, 508, 552, 600, 652, 704, 768, 832, 896, 960, 1024,
];

/// Long-window band edges at 16000, 12000, 11025 Hz: 43 bands of 1024 lines.
#[rustfmt::skip]
static LONG_5: [u16; 44] = [
    0, 8, 16, 24, 32, 40, 48, 56, 64, 72, 80, 88, 100, 112, 124, 136,
    148, 160, 172, 184, 196, 212, 228, 244, 260, 280, 300, 320, 344, 368, 396, 424,
    456, 492, 532, 572, 616, 664, 716, 772, 832, 896, 960, 1024,
];

/// Long-window band edges at 8000, 7350 Hz: 40 bands of 1024 lines.
#[rustfmt::skip]
static LONG_6: [u16; 41] = [
    0, 12, 24, 36, 48, 60, 72, 84, 96, 108, 120, 132, 144, 156, 172, 188,
    204, 220, 236, 252, 268, 288, 308, 328, 348, 372, 396, 420, 448, 476, 508, 544,
    580, 620, 664, 712, 764, 820, 880, 944, 1024,
];

/// Long-window band edges by sample rate index; `None` where no decoder decodes the rate.
pub static LONG: [Option<&[u16]>; 13] = [
    Some(&LONG_0),
    Some(&LONG_0),
    Some(&LONG_1),
    Some(&LONG_2),
    Some(&LONG_2),
    Some(&LONG_3),
    Some(&LONG_4),
    Some(&LONG_4),
    Some(&LONG_5),
    Some(&LONG_5),
    Some(&LONG_5),
    Some(&LONG_6),
    Some(&LONG_6),
];

/// Short-window band edges at 96000, 88200, 64000 Hz: 12 bands of 128 lines.
#[rustfmt::skip]
static SHORT_0: [u16; 13] = [
    0, 4, 8, 12, 16, 20, 24, 32, 40, 48, 64, 92, 128,
];

/// Short-window band edges at 48000, 44100, 32000 Hz: 14 bands of 128 lines.
#[rustfmt::skip]
static SHORT_1: [u16; 15] = [
    0, 4, 8, 12, 16, 20, 28, 36, 44, 56, 68, 80, 96, 112, 128,
];

/// Short-window band edges at 24000, 22050 Hz: 15 bands of 128 lines.
#[rustfmt::skip]
static SHORT_2: [u16; 16] = [
    0, 4, 8, 12, 16, 20, 24, 28, 36, 44, 52, 64, 76, 92, 108, 128,
];

/// Short-window band edges at 16000, 12000, 11025 Hz: 15 bands of 128 lines.
#[rustfmt::skip]
static SHORT_3: [u16; 16] = [
    0, 4, 8, 12, 16, 20, 24, 28, 32, 40, 48, 60, 72, 88, 108, 128,
];

/// Short-window band edges at 8000, 7350 Hz: 15 bands of 128 lines.
#[rustfmt::skip]
static SHORT_4: [u16; 16] = [
    0, 4, 8, 12, 16, 20, 24, 28, 36, 44, 52, 60, 72, 88, 108, 128,
];

/// Short-window band edges by sample rate index; `None` where no decoder decodes the rate.
pub static SHORT: [Option<&[u16]>; 13] = [
    Some(&SHORT_0),
    Some(&SHORT_0),
    Some(&SHORT_0),
    Some(&SHORT_1),
    Some(&SHORT_1),
    Some(&SHORT_1),
    Some(&SHORT_2),
    Some(&SHORT_2),
    Some(&SHORT_3),
    Some(&SHORT_3),
    Some(&SHORT_3),
    Some(&SHORT_4),
    Some(&SHORT_4),
];

/// The band below which TNS filters reach in long windows, by sample rate index (0 where unmeasured).
pub static TNS_LONG: [u8; 13] = [31, 31, 34, 40, 42, 51, 46, 46, 42, 42, 42, 39, 39];

/// The band below which TNS filters reach in short windows, by sample rate index (0 where unmeasured).
pub static TNS_SHORT: [u8; 13] = [9, 9, 10, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14];
