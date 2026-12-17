//! The level an AV1 stream claims: the lowest of the AV1 specification's annex A (tables A.1 and
//! A.2) whose limits it keeps. Its arithmetic is in 128 bits, as a frame rate's denominator times
//! a level's sample rate passes 64.

use super::super::{EncodeError, Level, unsupported};

/// One level's limits in annex A (tables A.1 and A.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelLimits {
    /// `seq_level_idx`.
    pub seq_level_idx: u8,
    /// `MaxPicSize`, in samples.
    pub max_pic_size: u64,
    /// `MaxHSize` and `MaxVSize`, in samples.
    pub max_size: [u64; 2],
    /// `MaxDisplayRate` and `MaxDecodeRate`, in samples a second.
    pub max_rates: [u64; 2],
    /// `MaxHeaderRate`, frame headers a second.
    pub max_header_rate: u64,
    /// `MainMbps`, in kbit/s.
    pub main_kbps: u64,
    /// `MainCR`, the Main tier's least compression ratio before the speed adjustment.
    pub main_cr: u64,
}

/// A row of [`LEVELS`], in the tables' order.
#[allow(clippy::too_many_arguments)]
const fn row(
    seq_level_idx: u8,
    max_pic_size: u64,
    h: u64,
    v: u64,
    display: u64,
    decode: u64,
    headers: u64,
    main_kbps: u64,
    main_cr: u64,
) -> LevelLimits {
    LevelLimits {
        seq_level_idx,
        max_pic_size,
        max_size: [h, v],
        max_rates: [display, decode],
        max_header_rate: headers,
        main_kbps,
        main_cr,
    }
}

/// Annex A's levels that name limits, smallest first: `seq_level_idx`, `MaxPicSize`,
/// `MaxHSize`, `MaxVSize`, `MaxDisplayRate`, `MaxDecodeRate`, `MaxHeaderRate`, `MainMbps` in
/// kbit/s and `MainCR`. The levels annex A leaves undefined (2.2, 2.3, 3.2, 3.3, 4.2, 4.3 and
/// 7.x) aren't used.
#[rustfmt::skip]
pub const LEVELS: [LevelLimits; 14] = [
    row(0, 147_456, 2048, 1152, 4_423_680, 5_529_600, 150, 1_500, 2),
    row(1, 278_784, 2816, 1584, 8_363_520, 10_454_400, 150, 3_000, 2),
    row(4, 665_856, 4352, 2448, 19_975_680, 24_969_600, 150, 6_000, 2),
    row(5, 1_065_024, 5504, 3096, 31_950_720, 39_938_400, 150, 10_000, 2),
    row(8, 2_359_296, 6144, 3456, 70_778_880, 77_856_768, 300, 12_000, 4),
    row(9, 2_359_296, 6144, 3456, 141_557_760, 155_713_536, 300, 20_000, 4),
    row(12, 8_912_896, 8192, 4352, 267_386_880, 273_715_200, 300, 30_000, 6),
    row(13, 8_912_896, 8192, 4352, 534_773_760, 547_430_400, 300, 40_000, 8),
    row(14, 8_912_896, 8192, 4352, 1_069_547_520, 1_094_860_800, 300, 60_000, 8),
    row(15, 8_912_896, 8192, 4352, 1_069_547_520, 1_176_502_272, 300, 60_000, 8),
    row(16, 35_651_584, 16384, 8704, 1_069_547_520, 1_176_502_272, 300, 60_000, 8),
    row(17, 35_651_584, 16384, 8704, 2_139_095_040, 2_189_721_600, 300, 100_000, 8),
    row(18, 35_651_584, 16384, 8704, 4_278_190_080, 4_379_443_200, 300, 160_000, 8),
    row(19, 35_651_584, 16384, 8704, 4_278_190_080, 4_706_009_088, 300, 160_000, 8),
];

/// The lowest level of [`LEVELS`] (Main tier), no higher than the device's `max_level`
/// (`StdVideoAV1Level`, numbered as `seq_level_idx`), that frames of `size` shown and decoded at
/// `frame_rate` fit: picture size, width and height, display and decode rates (every frame is
/// decoded and shown once), frame headers a second, and bitrate (`MainMbps`, the Main
/// profile's factor being 1). The bitrate is `peak`, in bit/s, under rate control. Under a
/// constant quantizer (`peak` none) nothing bounds the bitrate but the level itself, so it's the
/// most annex A lets frames of `size` take at `frame_rate` at that level ([`worst_case`]);
/// where no level's `MainMbps` holds that, the highest level that holds the rest, as a stream of
/// unknown bitrate may claim. [`Level::std`] and [`Level::idc`] are both its `seq_level_idx`.
pub fn level(
    size: [u32; 2],
    frame_rate: [u32; 2],
    peak: Option<u64>,
    max_level: u32,
) -> Result<Level, EncodeError> {
    let [width, height] = size.map(u128::from);
    let [num, den] = frame_rate.map(u128::from);
    let samples = width * height;
    let fitting: Vec<&LevelLimits> = LEVELS
        .iter()
        .take_while(|l| u32::from(l.seq_level_idx) <= max_level)
        .filter(|l| {
            let [h, v] = l.max_size.map(u128::from);
            samples <= u128::from(l.max_pic_size)
                && width <= h
                && height <= v
                && l.max_rates
                    .iter()
                    .all(|&rate| samples * num <= u128::from(rate) * den)
                && num <= u128::from(l.max_header_rate) * den
        })
        .collect();
    let bitrate_fits = |l: &LevelLimits| {
        let most = u128::from(l.main_kbps) * 1_000 * den;
        match peak {
            Some(peak) => u128::from(peak) * den <= most,
            None => worst_case(samples, [num, den], l) * num <= most,
        }
    };
    let chosen = fitting.iter().find(|l| bitrate_fits(l)).or(match peak {
        Some(_) => None,
        None => fitting.last(),
    });
    chosen
        .map(|l| Level {
            std: u32::from(l.seq_level_idx),
            idc: l.seq_level_idx,
        })
        .ok_or_else(|| {
            unsupported(
                "no AV1 level the device offers takes this picture size, frame rate and bitrate"
                    .to_owned(),
            )
        })
}

/// The most bits one frame of `samples` luma samples may take at level `l`, shown at
/// `frame_rate`: annex A's `UnCompressedSize` over its `MinPicCompressRatio`, plus the 128
/// bytes `CompressedSize` leaves out. `MinPicCompressRatio` is `MainCR` times `SpeedAdj` (the
/// decode rate over `MaxDisplayRate`), and at least 0.8, for a moving picture in the Main tier.
/// Times the frame rate, it's the most bits a second such frames come to.
pub fn worst_case(samples: u128, [num, den]: [u128; 2], l: &LevelLimits) -> u128 {
    // UnCompressedSize for the Main profile (PicSizeProfileFactor 15).
    let uncompressed = samples * 15 / 8;
    // Over a ratio of 0.8, and over MainCR · samples · num / (den · MaxDisplayRate): the smaller
    // quotient is the larger ratio's.
    let at_floor = uncompressed * 5 / 4;
    let adjusted_ratio_den = u128::from(l.main_cr) * samples * num;
    let at_adjusted = match adjusted_ratio_den {
        0 => at_floor,
        d => uncompressed * den * u128::from(l.max_rates[0]) / d,
    };
    (at_floor.min(at_adjusted) + 128) * 8
}

#[cfg(test)]
mod tests;
