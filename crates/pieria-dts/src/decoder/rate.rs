//! XBR's residual subband samples (`crate::xbr`) added to the core's and the extension channels'
//! before the filter bank: its first channel set to the core's channels, each set after it to
//! the channels of the XCH or XXCH set in its place.

use pieria_core::Error;

use super::extended::{Outcome, Parts};
use super::{Decoder, Ranges};
use crate::header::Header;
use crate::xbr::{self, Target};

impl Decoder {
    /// Adds the XBR residuals in the frame's substream, if it has some, to the subband samples
    /// of the core, `h` its header and `ranges` its subframes, and of the extension sets.
    /// Damaged XBR data leave the frame as it was coded and marked damaged; XBR this decoder
    /// doesn't decode, for channels a set doesn't have or over X96, leaves it incomplete.
    pub(super) fn xbr(
        &mut self,
        parts: &Parts<'_>,
        h: &Header,
        ranges: &Ranges,
    ) -> Result<Outcome, Error> {
        let Some((offset, size)) = parts.asset.as_ref().and_then(|a| a.xbr) else {
            return Ok(Outcome::default());
        };
        let data = parts
            .asset
            .as_ref()
            .and_then(|a| a.data.get(offset..offset + size));
        let added = match data {
            Some(data) => self.add_xbr(data, h, ranges),
            None => Err(Error::Invalid {
                at: 0,
                what: "DTS-HD XBR data past their asset",
            }),
        };
        match added {
            Ok(skipped) => Ok(Outcome {
                skipped,
                damaged: false,
            }),
            Err(Error::Invalid { .. } | Error::Truncated { .. }) => Ok(Outcome {
                skipped: false,
                damaged: true,
            }),
            Err(e) => Err(e),
        }
    }

    /// [`Self::xbr`] on the XBR frame `data`, without its handling of damage; says whether it
    /// was stepped over. Nothing is added unless every set decodes.
    fn add_xbr(&mut self, data: &[u8], h: &Header, ranges: &Ranges) -> Result<bool, Error> {
        // X96 doubles the subbands the residuals go to, which wasn't observed.
        if self.wide.active {
            return Ok(true);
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
            silent: false,
        }];
        for (set, extra) in self.sets.iter().zip(self.extra.iter_mut()) {
            targets.push(Target {
                subbands: &mut extra.subbands,
                channels: set.header.channels,
                shuff: &set.header.shuff,
                transients: &extra.transients,
                silent: set.silent,
            });
        }
        let added = xbr::apply(data, &mut targets, &slots, h.sync_each, &mut self.residual)?;
        Ok(!added)
    }
}
