//! Trimming a link's audio, a page at a time: a page's blocks are held until its granule
//! position is known, as the stream's last page is cut to end there.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits};

use super::Decoded;
use crate::decoder::{FloatBlock, SAMPLE_RATE};

/// The function trimmed blocks go to.
type Each<'a> = dyn FnMut(&FloatBlock<'_>) -> Result<ControlFlow<()>, Error> + 'a;

/// A link's audio held until its page's granule position is known.
pub(super) struct Trim {
    /// Each channel's samples since the last page's end.
    held: Vec<Vec<f32>>,
    /// Samples at the start still to drop: what is left of the pre-skip.
    skip: u64,
    /// The granule position of the last page that gave one, where the next page starts.
    page_start: u64,
    /// The held samples, planar, as handed out.
    out: Vec<f32>,
    limits: Limits,
}

impl Trim {
    /// A trim of `channels` channels that drops `pre_skip` samples from the start.
    pub(super) fn new(channels: usize, pre_skip: u64, limits: Limits) -> Self {
        Self {
            held: vec![Vec::new(); channels],
            skip: pre_skip,
            page_start: 0,
            out: Vec::new(),
            limits,
        }
    }

    /// Takes in a packet's `block`, which ends a page at `granule` if it's given, and the
    /// stream if `last`; says whether `each` stopped. A page holding more samples than the
    /// limits allow is an error.
    pub(super) fn push(
        &mut self,
        block: &FloatBlock<'_>,
        granule: Option<u64>,
        last: bool,
        done: &mut Decoded,
        each: &mut Each<'_>,
    ) -> Result<bool, Error> {
        let held = self.held.first().map_or(0, Vec::len) + block.len;
        let bytes = (held as u64).saturating_mul(4 * self.held.len() as u64);
        self.limits.allocation(bytes, 0)?;
        for (c, held) in self.held.iter_mut().enumerate() {
            held.extend_from_slice(block.channel(c).unwrap_or_default());
        }
        self.page_end(granule, last, done, each)
    }

    /// Hands out the held samples if a page ends here, at `granule`: for the stream's `last`
    /// page, only those before its granule position, counted from the page before's; says
    /// whether `each` stopped.
    pub(super) fn page_end(
        &mut self,
        granule: Option<u64>,
        last: bool,
        done: &mut Decoded,
        each: &mut Each<'_>,
    ) -> Result<bool, Error> {
        let Some(g) = granule else {
            return Ok(false);
        };
        let held = self.held.first().map_or(0, Vec::len) as u64;
        let keep = if last {
            g.saturating_sub(self.page_start).min(held)
        } else {
            held
        };
        self.page_start = g;
        self.flush(keep, done, each)
    }

    /// Hands out everything held at the end of a link that ended without its last page; says
    /// whether `each` stopped.
    pub(super) fn finish(
        &mut self,
        done: &mut Decoded,
        each: &mut Each<'_>,
    ) -> Result<bool, Error> {
        let held = self.held.first().map_or(0, Vec::len) as u64;
        self.flush(held, done, each)
    }

    /// Hands out the first `keep` held samples, less what is left of the pre-skip, and lets go
    /// of the rest.
    fn flush(&mut self, keep: u64, done: &mut Decoded, each: &mut Each<'_>) -> Result<bool, Error> {
        let dropped = self.skip.min(keep);
        self.skip -= dropped;
        // Both are at most the samples held.
        let (from, to) = (dropped as usize, keep as usize);
        self.out.clear();
        for held in &mut self.held {
            self.out
                .extend_from_slice(held.get(from..to).unwrap_or_default());
            held.clear();
        }
        let len = to - from;
        if len == 0 {
            return Ok(false);
        }
        done.samples += len as u64;
        let block = FloatBlock {
            sample_rate: SAMPLE_RATE,
            channels: u8::try_from(self.held.len()).unwrap_or(u8::MAX),
            len,
            samples: &self.out,
        };
        Ok(each(&block)?.is_break())
    }
}
