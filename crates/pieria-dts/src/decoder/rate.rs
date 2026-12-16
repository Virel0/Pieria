//! XBR's residual subband samples (`crate::xbr`) added to the core's and the extension channels'
//! before the filter bank: its first channel set to the core's channels, each set after it to
//! the channels of the XCH or XXCH set in its place.

use pieria_core::Error;

use super::extended::{Outcome, Parts};
use super::{Decoder, Ranges};
use crate::header::{BANDS, CHANNELS, Header};
use crate::subframe::SLOTS;
use crate::xbr::{self, Target};

impl Decoder {
    /// Adds the XBR residuals in the frame's substream, if it has some, to the subband samples
    /// of the core, `h` its header and `ranges` its subframes, and of the extension sets.
    /// Damaged XBR data mark the frame damaged, the residuals read before the damage added, as
    /// ffmpeg's decoder adds them (`crate::xbr::apply`); XBR this decoder doesn't decode, for
    /// channels a set doesn't have or over X96, leaves it incomplete.
    pub(super) fn xbr(
        &mut self,
        parts: &Parts<'_>,
        h: &Header,
        ranges: &Ranges,
    ) -> Result<Outcome, Error> {
        let Some((offset, size)) = parts.asset.as_ref().and_then(|a| a.xbr) else {
            return Ok(Outcome::default());
        };
        let Some(data) = parts
            .asset
            .as_ref()
            .and_then(|a| a.data.get(offset..offset + size))
        else {
            return Ok(Outcome {
                skipped: false,
                damaged: true,
            });
        };
        // X96 doubles the subbands the residuals go to, which wasn't observed.
        if self.wide.active {
            return Ok(Outcome {
                skipped: true,
                damaged: false,
            });
        }
        let slots: Vec<(usize, usize)> = ranges
            .0
            .iter()
            .take(ranges.1)
            .map(|&(at, n, _)| (at, n))
            .collect();
        let mut targets = vec![Target {
            subbands: &mut self.subbands,
            channels: h.channels,
            shuff: &h.shuff,
            transients: &self.transients,
        }];
        // A set standing in, silent, for damaged data takes residuals that never sound: its
        // channels come out silent and its subband samples are decoded afresh next frame.
        for (set, extra) in self.sets.iter().zip(self.extra.iter_mut()) {
            targets.push(Target {
                subbands: &mut extra.subbands,
                channels: set.header.channels,
                shuff: &set.header.shuff,
                transients: &extra.transients,
            });
        }
        let residual = self
            .residual
            .get_or_insert_with(|| Box::new([[[0.0; BANDS]; SLOTS]; CHANNELS]));
        let applied = xbr::apply(data, &mut targets, &slots, h.sync_each, residual)?;
        Ok(Outcome {
            skipped: applied.is_none(),
            damaged: applied == Some(true),
        })
    }
}
