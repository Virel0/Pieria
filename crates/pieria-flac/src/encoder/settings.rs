//! What to encode and how hard to work at it: the stream's shape, the block size and a
//! compression level from 0 to 8, which picks the tools in [`Tools`].

use pieria_core::Error;

/// The stream to encode and how: [`Settings::new`] gives blocks of 4096 samples at level 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Samples per second, 1 to 1,048,575 (STREAMINFO's 20 bits).
    pub sample_rate: u32,
    /// Channels, 1 to 8, in FLAC's order (RFC 9639, 9.1.3).
    pub channels: u8,
    /// Bits per sample, 4 to 32.
    pub bits_per_sample: u8,
    /// Samples per channel in each frame but the last, 16 to 65535.
    pub block_size: u16,
    /// How hard to work at compression, 0 (fastest) to 8 (smallest); the levels are listed in
    /// `docs/decisions/flac-encoder.md`.
    pub level: u8,
}

impl Settings {
    /// Settings for a stream of this shape, in blocks of 4096 samples at level 5.
    pub fn new(sample_rate: u32, channels: u8, bits_per_sample: u8) -> Self {
        Self {
            sample_rate,
            channels,
            bits_per_sample,
            block_size: 4096,
            level: 5,
        }
    }

    /// Refuses settings a FLAC stream can't carry.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let what = if !(1..=0xF_FFFF).contains(&self.sample_rate) {
            "a sample rate outside 1 to 1048575"
        } else if !(1..=8).contains(&self.channels) {
            "a channel count outside 1 to 8"
        } else if !(4..=32).contains(&self.bits_per_sample) {
            "a bit depth outside 4 to 32"
        } else if self.block_size < 16 {
            "a block size below 16"
        } else if self.level > 8 {
            "a compression level above 8"
        } else {
            return Ok(());
        };
        Err(Error::Unsupported { at: 0, what })
    }
}

/// The tools a level uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tools {
    /// The highest linear predictor order, or 0 for fixed predictors alone. At most 12, the
    /// streamable subset's limit for sample rates up to 48 kHz (RFC 9639, 7).
    pub(crate) max_lpc_order: usize,
    /// The highest partition order for the residual, at most 8 as the subset asks.
    pub(crate) max_partition_order: u32,
    /// Whether a stereo frame's coding is chosen by encoding left, right, mid and side in full,
    /// rather than by a quick estimate.
    pub(crate) full_stereo: bool,
    /// How many of the most promising orders are tried, each encoded and the smallest kept.
    pub(crate) orders: usize,
    /// The coefficient precisions tried for each order, in bits.
    pub(crate) precisions: &'static [u32],
}

/// Each level's tools; `docs/decisions/flac-encoder.md` lists them, with how each level
/// compared in size and time with ffmpeg's.
const LEVELS: [Tools; 9] = [
    tools(0, 3, false, 1, &[]),
    tools(0, 4, false, 1, &[]),
    tools(0, 5, false, 1, &[]),
    tools(6, 4, false, 1, &[15]),
    tools(8, 5, false, 1, &[15]),
    tools(12, 5, false, 1, &[15]),
    tools(12, 6, false, 2, &[15]),
    tools(12, 6, false, 3, &[15, 12]),
    tools(12, 6, true, 3, &[15, 12]),
];

const fn tools(
    max_lpc_order: usize,
    max_partition_order: u32,
    full_stereo: bool,
    orders: usize,
    precisions: &'static [u32],
) -> Tools {
    Tools {
        max_lpc_order,
        max_partition_order,
        full_stereo,
        orders,
        precisions,
    }
}

impl Tools {
    /// Level `level`'s tools; above the highest, the highest's.
    pub(crate) fn level(level: u8) -> Self {
        let last = LEVELS.len() - 1;
        LEVELS
            .get(usize::from(level).min(last))
            .copied()
            .unwrap_or(tools(0, 0, false, 1, &[]))
    }
}

#[cfg(test)]
mod tests;
