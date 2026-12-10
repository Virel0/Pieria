//! HEVC's presentation times: picture order counts (ITU-T H.265, 8.3.1), and frames held as
//! many as `sps_max_num_reorder_pics` says may be reordered (C.5.2). An IRAP picture that
//! starts a coded video sequence (`NoRaslOutputFlag`: an IDR or BLA picture, or a CRA picture
//! first in the stream or after an end of sequence or bitstream) starts the counts afresh.

use pieria_core::Limits;
use pieria_headers::hevc::{
    NalHeader, PicOrderCntState, Pps, Sps, parse_picture, parse_sequence, parse_slice_header,
    picture_ids, slice_pps_id,
};
use pieria_headers::nal;

use super::{MOST_FRAMES, Reorder, SLICE_HEADER, units};

/// NAL unit types (H.265, table 7-1): the end of a sequence, and of the bitstream.
const END_OF_SEQUENCE: u8 = 36;
const END_OF_BITSTREAM: u8 = 37;

/// The NAL unit type in a unit's first byte (7.3.1.2).
fn unit_type(first: u8) -> u8 {
    (first >> 1) & 0x3F
}

/// Whether a unit whose first byte is `first` ends a sequence or the bitstream.
fn ends(first: u8) -> bool {
    matches!(unit_type(first), END_OF_SEQUENCE | END_OF_BITSTREAM)
}

/// Whether a unit whose first byte is `first` is a slice segment (types 0 to 31, the coded
/// slices and those reserved for them).
fn is_slice(first: u8) -> bool {
    unit_type(first) < 32
}

/// Works out an HEVC stream's presentation times, a frame at a time in decode order.
#[derive(Debug)]
pub struct HevcOrder {
    sps: Vec<Sps>,
    pps: Vec<Pps>,
    counts: PicOrderCntState,
    reorder: Reorder,
    last_count: i64,
    /// Whether the next picture is the first of the stream or follows an end of sequence or of
    /// the bitstream, so that a CRA picture starts a coded video sequence.
    first: bool,
    limits: Limits,
}

impl HevcOrder {
    /// An order for a stream starting at a keyframe, with `setup`, Annex B data holding
    /// parameter sets (such as the stream's setup data and first frame), read first.
    pub fn new(setup: &[u8], limits: Limits) -> Self {
        let mut order = Self {
            sps: Vec::new(),
            pps: Vec::new(),
            counts: PicOrderCntState::new(),
            reorder: Reorder::default(),
            last_count: 0,
            first: true,
            limits,
        };
        for unit in nal::annex_b(setup) {
            order.parameter_set(unit);
        }
        order
    }

    /// How many frames may come before a frame's presentation time is known: the first sequence
    /// parameter set's `sps_max_num_reorder_pics` for its highest sub-layer, or as many as the
    /// buffer holds without one.
    pub fn window(&self) -> usize {
        self.sps.first().map_or(MOST_FRAMES, |s| {
            usize::from(s.highest_ordering().max_num_reorder_pics).min(MOST_FRAMES)
        })
    }

    /// Takes the next frame in decode order, `frame` in Annex B, decoded at `decode`, and gives
    /// the frames whose presentation times are now known: each one's decode time and
    /// presentation time. A frame whose slice can't be read is shown where it's decoded.
    pub fn push(&mut self, decode: u64, frame: &[u8]) -> Vec<(u64, u64)> {
        let mut slice = None;
        for unit in units(frame, is_slice) {
            match unit.first().copied() {
                Some(h) if is_slice(h) => {
                    slice = Some(unit);
                    break;
                }
                Some(h) if ends(h) => self.first = true,
                _ => self.parameter_set(unit),
            }
        }
        let (count, fresh) = slice
            .and_then(|s| self.count(s.get(..SLICE_HEADER).unwrap_or(s)))
            .unwrap_or((self.last_count, false));
        self.last_count = count;
        // An end after the slice, among the units the rest of the frame holds, makes the next
        // picture start afresh.
        if let Some(s) = slice {
            self.first = nal::annex_b(s)
                .iter()
                .any(|u| u.first().is_some_and(|&h| ends(h)));
        }
        let window = self.window();
        self.reorder.push(decode, count, fresh, window)
    }

    /// Gives the frames still held, at the stream's end.
    pub fn finish(&mut self) -> Vec<(u64, u64)> {
        self.reorder.finish()
    }

    /// The order count of the picture the slice segment `unit` starts, and whether it starts
    /// a coded video sequence.
    fn count(&mut self, unit: &[u8]) -> Option<(i64, bool)> {
        let pps_id = slice_pps_id(unit).ok()?;
        let pps = self
            .pps
            .iter()
            .find(|p| p.pps_pic_parameter_set_id == pps_id)?;
        let sps = self
            .sps
            .iter()
            .find(|s| s.sps_seq_parameter_set_id == pps.pps_seq_parameter_set_id)?;
        let slice = parse_slice_header(unit, sps, pps, None, &self.limits).ok()?;
        let h = slice.nal;
        let fresh = h.is_irap() && (h.is_idr() || h.is_bla() || self.first);
        let count = self.counts.next(sps, &slice, fresh).ok()?;
        Some((i64::from(count), fresh))
    }

    /// Keeps the parameter set `unit`, replacing the one of its ID; anything else is passed over.
    fn parameter_set(&mut self, unit: &[u8]) {
        match unit.first().map(|&h| unit_type(h)) {
            Some(NalHeader::SPS) => {
                if let Ok(sps) = parse_sequence(unit, &self.limits) {
                    self.sps
                        .retain(|s| s.sps_seq_parameter_set_id != sps.sps_seq_parameter_set_id);
                    self.sps.push(sps);
                }
            }
            Some(NalHeader::PPS) => {
                let Ok((_, sps_id)) = picture_ids(unit) else {
                    return;
                };
                let Some(sps) = self
                    .sps
                    .iter()
                    .find(|s| s.sps_seq_parameter_set_id == sps_id)
                else {
                    return;
                };
                if let Ok(pps) = parse_picture(unit, sps) {
                    self.pps
                        .retain(|p| p.pps_pic_parameter_set_id != pps.pps_pic_parameter_set_id);
                    self.pps.push(pps);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
