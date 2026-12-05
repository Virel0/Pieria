//! Trimming a link's audio by its granule positions, a page at a time: a page's blocks are held
//! until its granule position is known, as the first page's says how much of the start to drop
//! and the last's how much of the end.

use pieria_core::Error;
use pieria_core::audio::FloatBlock;

use super::{Decoded, Each};

/// A link's audio held until its page's granule position is known.
pub(super) struct Trim {
    /// Each channel's samples since the last page's end.
    held: Vec<Vec<f32>>,
    sample_rate: u32,
    /// Samples decoded before the held ones, untrimmed.
    decoded: u64,
    /// Samples at the start to drop, once the first audio page's granule position is known.
    skip: Option<u64>,
    /// The last granule position seen, for a file that ends without its last page.
    granule: Option<u64>,
    /// The held samples, planar, as handed out.
    out: Vec<f32>,
}

impl Trim {
    pub(super) fn new(channels: usize) -> Self {
        Self {
            held: vec![Vec::new(); channels],
            sample_rate: 0,
            decoded: 0,
            skip: None,
            granule: None,
            out: Vec::new(),
        }
    }

    /// Takes in a packet's `block`, which ends a page at `granule` if it's given, and the
    /// stream if `last`; says whether `each` stopped.
    pub(super) fn push(
        &mut self,
        block: &FloatBlock<'_>,
        granule: Option<u64>,
        last: bool,
        done: &mut Decoded,
        each: &mut Each<'_>,
    ) -> Result<bool, Error> {
        self.sample_rate = block.sample_rate;
        for (c, held) in self.held.iter_mut().enumerate() {
            held.extend_from_slice(block.channel(c).unwrap_or_default());
        }
        self.page_end(granule, last, done, each)
    }

    /// Hands out the held samples if a page ends here, at `granule`, trimmed as its granule
    /// position says; says whether `each` stopped.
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
        let through = self.decoded + held;
        // A first audio page that is also the last says where the stream ends, not where it
        // starts: its shortfall is padding at the end, as libvorbis takes it.
        let first = self.skip.is_none();
        let skip = *self.skip.get_or_insert(if first && last {
            0
        } else {
            through.saturating_sub(g)
        });
        self.granule = Some(g);
        let end = if last {
            g.saturating_add(skip)
        } else {
            u64::MAX
        };
        self.flush(end, done, each)
    }

    /// Hands out what's held at the file's end, trimmed by the last granule position seen as if
    /// its page were the last; says whether `each` stopped.
    pub(super) fn finish(
        &mut self,
        done: &mut Decoded,
        each: &mut Each<'_>,
    ) -> Result<bool, Error> {
        let end = match (self.granule, self.skip) {
            (Some(g), Some(skip)) => g.saturating_add(skip),
            _ => u64::MAX,
        };
        self.flush(end, done, each)
    }

    /// Hands out the held samples that lie between the skip at the start and `end`.
    fn flush(&mut self, end: u64, done: &mut Decoded, each: &mut Each<'_>) -> Result<bool, Error> {
        let held = self.held.first().map_or(0, Vec::len) as u64;
        let start = self.decoded;
        self.decoded += held;
        let from = self.skip.unwrap_or(0).clamp(start, start + held) - start;
        let to = end.clamp(start, start + held) - start;
        let len = to.saturating_sub(from) as usize;
        self.out.clear();
        for held in &mut self.held {
            self.out.extend_from_slice(
                held.get(from as usize..from as usize + len)
                    .unwrap_or_default(),
            );
            held.clear();
        }
        if len == 0 {
            return Ok(false);
        }
        done.samples += len as u64;
        let block = FloatBlock {
            sample_rate: self.sample_rate,
            channels: u8::try_from(self.held.len()).unwrap_or(u8::MAX),
            len,
            samples: &self.out,
        };
        Ok(each(&block)?.is_break())
    }
}
