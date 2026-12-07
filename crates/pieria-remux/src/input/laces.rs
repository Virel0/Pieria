//! Times for the audio frames of a Matroska block, laced or not, as ffmpeg's reading of the file
//! gives them (`docs/observations/ts-audio-only.md`): a block lasting B ticks, its BlockDuration
//! or, without one, its n frames' DefaultDuration added up and rounded down, has its k-th frame
//! at floor(k·B/n) ticks after the block's time, lasting up to the next frame's place, the last
//! up to B. `pieria-mkv` says where each frame sits in its lace, so each is placed as it's read,
//! without holding its block.

use pieria_core::Error;
use pieria_mkv::Lace;

/// Places one audio track's frames within their blocks.
#[derive(Debug, Clone, Copy)]
pub(super) struct Laces {
    /// The track's DefaultDuration, in nanoseconds.
    default_ns: Option<u64>,
    /// Nanoseconds per tick.
    scale: u64,
}

impl Laces {
    /// For a track whose DefaultDuration is `default_ns`, in a file whose ticks are `scale`
    /// nanoseconds.
    pub(super) fn new(default_ns: Option<u64>, scale: u64) -> Self {
        Self {
            default_ns,
            scale: scale.max(1),
        }
    }

    /// Where the frame at `lace` in a block whose BlockDuration is `block_duration` goes: ticks
    /// after the block's time, and how long it lasts, where that's known. Laced frames whose
    /// block lasts no known time are refused.
    pub(super) fn place(
        &self,
        lace: Lace,
        block_duration: Option<u64>,
    ) -> Result<(u64, Option<u64>), Error> {
        let n = u64::from(lace.count.max(1));
        let lasts = block_duration.or_else(|| {
            self.default_ns
                .map(|ns| u128::from(ns) * u128::from(n) / u128::from(self.scale))
                .and_then(|ticks| u64::try_from(ticks).ok())
        });
        let Some(lasts) = lasts else {
            return if n > 1 {
                Err(Error::Unsupported {
                    at: 0,
                    what: "laced audio frames without a default duration",
                })
            } else {
                Ok((0, None))
            };
        };
        let place = |k: u64| {
            let ticks = u128::from(lasts) * u128::from(k) / u128::from(n);
            u64::try_from(ticks).unwrap_or(u64::MAX)
        };
        let k = u64::from(lace.index);
        let at = place(k);
        Ok((at, Some(place(k.saturating_add(1)).saturating_sub(at))))
    }
}

#[cfg(test)]
mod tests;
