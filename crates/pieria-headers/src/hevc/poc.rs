//! HEVC picture order counts (ITU-T H.265, 8.3.1).

use pieria_core::Error;

use super::slice::SliceHeader;
use super::sps::Sps;
use crate::invalid;

/// What working out the next picture's order count needs from the pictures before it: the
/// LSB and MSB of `prevTid0Pic`, the last picture of temporal sub-layer 0 that isn't RASL,
/// RADL or a sub-layer non-reference picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PicOrderCntState {
    prev: Option<(u32, i64)>,
}

impl PicOrderCntState {
    /// A state for the start of a stream.
    pub fn new() -> Self {
        Self::default()
    }

    /// `PicOrderCntVal` of the picture whose first slice segment header is `slice` (8-1, 8-2),
    /// under `sps`; `no_rasl_output` is `NoRaslOutputFlag`, which sets an IRAP picture's MSB
    /// to 0. A picture that isn't such an IRAP picture, with no picture before it, counts from
    /// an MSB of 0. Refused: a count outside 32 bits.
    pub fn next(
        &mut self,
        sps: &Sps,
        slice: &SliceHeader,
        no_rasl_output: bool,
    ) -> Result<i32, Error> {
        let lsb = slice.slice_pic_order_cnt_lsb;
        let max = i64::from(sps.max_pic_order_cnt_lsb());
        let msb = match self.prev {
            _ if slice.nal.is_irap() && no_rasl_output => 0,
            None => 0,
            Some((prev_lsb, prev_msb)) => {
                let (lsb, prev_lsb) = (i64::from(lsb), i64::from(prev_lsb));
                if lsb < prev_lsb && prev_lsb - lsb >= max / 2 {
                    prev_msb + max
                } else if lsb > prev_lsb && lsb - prev_lsb > max / 2 {
                    prev_msb - max
                } else {
                    prev_msb
                }
            }
        };
        let poc = i32::try_from(msb + i64::from(lsb))
            .map_err(|_| invalid("a picture order count outside 32 bits"))?;
        let h = slice.nal;
        if h.temporal_id == 0 && !h.is_rasl() && !h.is_radl() && !h.is_sub_layer_non_reference() {
            self.prev = Some((lsb, msb));
        }
        Ok(poc)
    }
}

#[cfg(test)]
mod tests;
