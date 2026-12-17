//! Subbands 0 and 1 of the high resolution grid chunk (table 9-24, ID 0x40): after its quantizer
//! profile byte, the LPC codes of both subbands, channels and halves of the frame, the time
//! samples of both channels of each subband after its stereo byte, then each subband's and
//! channel's scale factors, all as `docs/observations/dts-lbr.md` records of ffmpeg's decoder.
//! Where the chunk runs out, the samples not read are 0, and so are the scale factors.

use super::grid::read_band;
use super::lpc::{ORDER, SETS};
use super::samples::{Bits, NEEDED, quantizer_of, read_samples};
use super::{CHANNELS, LOW, SAMPLES, VALUES};
use crate::lbr::bits::Clamped;

/// The bits of a set of LPC codes, read where as many bits are left.
const LPC_BITS: usize = 4 * ORDER;

/// What the chunk gives for subbands 0 and 1, each indexed by subband, then channel.
#[derive(Debug, Clone)]
pub(in crate::lbr) struct LowBands {
    /// Each subband's and channel's LPC code sets, one for each half of the frame, where read.
    pub(super) lpc: [[[Option<[u8; ORDER]>; SETS]; CHANNELS]; LOW],
    /// Each subband's stereo byte: bit i set makes samples 16 · i to 16 · i + 15 a sum and a
    /// difference.
    pub(super) stereo: [u8; LOW],
    /// The samples as dequantized, the first `count` of them read.
    pub(super) values: [[[f32; SAMPLES]; CHANNELS]; LOW],
    /// How many samples were read.
    pub(super) count: [[usize; CHANNELS]; LOW],
    /// The scale factors, one for each 16 samples, as bytes.
    pub(super) levels: [[[u8; VALUES]; CHANNELS]; LOW],
}

impl LowBands {
    /// Nothing read: no codes, no samples and scale factors of 0.
    pub(in crate::lbr) fn none() -> Self {
        Self {
            lpc: [[[None; SETS]; CHANNELS]; LOW],
            stereo: [0; LOW],
            values: [[[0.0; SAMPLES]; CHANNELS]; LOW],
            count: [[0; CHANNELS]; LOW],
            levels: [[[0; VALUES]; CHANNELS]; LOW],
        }
    }

    /// Reads a high resolution grid chunk, its quantizer profile byte first. A chunk too short
    /// for what it should hold keeps what was read.
    pub(in crate::lbr) fn read(data: &[u8]) -> Self {
        let mut out = Self::none();
        let mut r = Bits::new(data);
        if out.read_samples(&mut r).is_some() {
            let mut c = Clamped::new(data, data.len());
            for _ in 0..8 * data.len() - r.left {
                c.bits(1);
            }
            for band in out.levels.iter_mut().flatten() {
                if read_band(&mut c, band).is_err() {
                    break;
                }
            }
        }
        out
    }

    /// The profile, the LPC codes and the samples, `None` where the chunk ran out before the
    /// scale factors.
    fn read_samples(&mut self, r: &mut Bits<'_>) -> Option<()> {
        let profile = r.bits(8)? as u8;
        for set in self.lpc.iter_mut().flatten().flatten() {
            if r.left >= LPC_BITS {
                let mut codes = [0; ORDER];
                for c in &mut codes {
                    *c = r.bits(4)? as u8;
                }
                *set = Some(codes);
            }
        }
        for subband in 0..LOW {
            if r.left >= NEEDED {
                *self.stereo.get_mut(subband)? = r.bits(8)? as u8;
            }
            let quantizer = quantizer_of(profile, subband);
            for channel in 0..CHANNELS {
                let packed = r.need(NEEDED)?.bits(1)? == 0;
                let values = self.values.get_mut(subband)?.get_mut(channel)?;
                let count = read_samples(r, quantizer, packed, values);
                *self.count.get_mut(subband)?.get_mut(channel)? = count;
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests;
