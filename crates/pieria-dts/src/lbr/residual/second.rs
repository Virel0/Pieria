//! The second time samples chunk (table 9-25's TimeSamples 2, ID 0x60), as
//! `docs/observations/dts-lbr.md` records of ffmpeg's decoder: grid 2's second and third bands,
//! then up to 12 entries, each a subband index, its grid 3 values the first time the subband
//! comes, a stereo byte, the coding method and the samples of the pair's first channel, each
//! read only with 28 bits or more left at its index. ffmpeg's decoder reads nothing after them.

use super::SAMPLES;
use super::samples::{Bits, NEEDED, TimeSamples, quantizer_of, read_samples};

/// The positions of the entries: table 9-28's loop from subband 6 to `nMaxMonoSubband`, 18 at
/// 48 kHz. Each entry's quantizer is its position's, not its subband's.
const FIRST: usize = 6;
const END: usize = 18;
/// The position whose entry is preceded by grid 3's values of every subband from
/// [`BLOCK_START`] to the stream's `G3AvgOnlyStartSB` not read yet in the frame, in order; before
/// the others, only their own subband's, and from this position on none.
const BLOCK: usize = 12;
const BLOCK_START: usize = 4;
/// The bits of a subband index; an index below [`FIRST`] stands for [`FIRST`].
const INDEX_BITS: u32 = 5;
/// ffmpeg's decoder reads an entry only while this many bits or more of the chunk are left at its
/// index; with fewer the reading ends. It shows in the grid 3 values after the index, which need
/// 23 bits left where later ones need [`NEEDED`]; an entry's samples need more anyway.
const ENTRY_NEEDED: usize = 28;

impl TimeSamples {
    /// Reads a second time samples chunk under the high resolution grid chunk's quantizer
    /// profile byte, after the first chunk's reading; `grid_3_end` is the stream's
    /// `G3AvgOnlyStartSB`. A chunk too short for what it could hold keeps what was read.
    pub(in crate::lbr) fn read_second(&mut self, profile: u8, data: &[u8], grid_3_end: usize) {
        let mut r = Bits::new(data);
        let _ = self.read_second_into(profile, &mut r, grid_3_end);
    }

    /// [`Self::read_second`]'s reading, stopping where the chunk runs out, as the first chunk's
    /// does. A subband coded twice keeps the later samples.
    fn read_second_into(&mut self, profile: u8, r: &mut Bits<'_>, grid_3_end: usize) -> Option<()> {
        r.need(NEEDED)?;
        self.read_grid_2(r, 1)?;
        self.read_grid_2(r, 2)?;
        for position in FIRST..END {
            r.need(ENTRY_NEEDED)?;
            let subband = (r.bits(INDEX_BITS)? as usize).max(FIRST);
            if position == BLOCK {
                for s in BLOCK_START..grid_3_end {
                    if !*self.grid_3_read.get(s)? {
                        self.read_grid_3(r, s)?;
                    }
                }
            } else if position < BLOCK && !*self.grid_3_read.get(subband)? {
                self.read_grid_3(r, subband)?;
            }
            if r.left >= NEEDED {
                *self.stereo.get_mut(subband)? = r.bits(8)? as u8;
            }
            let packed = r.need(NEEDED)?.bits(1)? == 0;
            let quantizer = quantizer_of(profile, position);
            let (values, count) = (self.values.get_mut(subband)?, self.count.get_mut(subband)?);
            *count = read_samples(r, quantizer, packed, values);
            if (1..SAMPLES).contains(count) {
                self.cut[1] = Some(subband);
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests;
