//! When each frame of an H.264 stream is shown, for a container that stores only the order
//! frames are decoded in, as AVI does: from each picture's order count (ITU-T H.264, clause
//! 8.2.1), with the frames output as the decoded picture buffer's "bumping" puts them out
//! (clause C.4.5.3).
//!
//! A frame's presentation time is one of the stream's own decode times: the shown frames take
//! the decode times in turn, the first shown the earliest. Frames are held until as many more
//! have come as the stream may reorder (the sequence parameter set's `max_num_reorder_frames`,
//! else its decoded picture buffer's size), then the one with the lowest order count goes out.
//! An IDR picture, or one whose memory management resets the counts, first puts out every
//! frame held.

use pieria_core::Limits;
use pieria_headers::h264::{
    PicOrderCntState, Pps, Sps, dpb_frames, parse_picture, parse_sequence, parse_slice_header,
    picture_ids, slice_pps_id,
};
use pieria_headers::nal;

/// NAL unit types (table 7-1): slices, and the parameter sets.
const SLICE: u8 = 1;
const IDR_SLICE: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;

/// How much of a slice to read for its header: a header is under 2^16 bits (8 KiB), which
/// emulation prevention bytes lengthen by at most half. Reading a whole slice would take most
/// of a copy's time.
const SLICE_HEADER: usize = 12 * 1024;

/// The NAL units of Annex B data up to its first slice and that slice's rest, found as needed,
/// without searching the slice's data for the units after it.
fn units(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = data;
    std::iter::from_fn(move || {
        let start = rest
            .windows(3)
            .position(|w| w == [0, 0, 1])?
            .saturating_add(3);
        let unit = rest.get(start..)?;
        let slice = unit
            .first()
            .is_some_and(|h| matches!(h & 0x1F, SLICE | IDR_SLICE));
        let end = if slice {
            unit.len()
        } else {
            unit.windows(3)
                .position(|w| w == [0, 0, 1])
                .unwrap_or(unit.len())
        };
        rest = unit.get(end..).unwrap_or_default();
        let unit = unit.get(..end).unwrap_or_default();
        let zeros = unit.iter().rev().take_while(|&&b| b == 0).count();
        unit.get(..unit.len() - zeros)
    })
}

/// The most frames H.264's decoded picture buffer holds.
const MOST_FRAMES: usize = 16;

/// A frame held until its presentation time is known.
#[derive(Debug, Clone, Copy)]
struct Held {
    /// How many resets of the order counts came before it.
    group: u64,
    /// Its order count.
    count: i64,
    /// Its decode time.
    decode: u64,
}

/// Works out an H.264 stream's presentation times, a frame at a time in decode order.
#[derive(Debug)]
pub struct H264Order {
    sps: Vec<Sps>,
    pps: Vec<Pps>,
    counts: PicOrderCntState,
    held: Vec<Held>,
    /// The decode times of the frames held, which none has taken as its presentation time.
    free: Vec<u64>,
    group: u64,
    last_count: i64,
    limits: Limits,
}

impl H264Order {
    /// An order for a stream starting at a keyframe, with `setup`, Annex B data holding
    /// parameter sets (such as the stream's setup data and first frame), read first.
    pub fn new(setup: &[u8], limits: Limits) -> Self {
        let mut order = Self {
            sps: Vec::new(),
            pps: Vec::new(),
            counts: PicOrderCntState::new(),
            held: Vec::new(),
            free: Vec::new(),
            group: 0,
            last_count: 0,
            limits,
        };
        for unit in nal::annex_b(setup) {
            order.parameter_set(unit);
        }
        order
    }

    /// How many frames may come before a frame's presentation time is known: also how many
    /// frames a frame may be shown before its own decode time, at most.
    pub fn window(&self) -> usize {
        let Some(sps) = self.sps.first() else {
            return MOST_FRAMES;
        };
        let restriction = sps.vui.as_ref().and_then(|v| v.restriction);
        match restriction {
            Some(r) => usize::try_from(r.max_num_reorder_frames).unwrap_or(MOST_FRAMES),
            None => dpb_frames(sps),
        }
        .min(MOST_FRAMES)
    }

    /// Takes the next frame in decode order, `frame` in Annex B, decoded at `decode`, and gives
    /// the frames whose presentation times are now known: each one's decode time and
    /// presentation time. A frame whose slice can't be read is shown where it's decoded.
    pub fn push(&mut self, decode: u64, frame: &[u8]) -> Vec<(u64, u64)> {
        let mut slice = None;
        for unit in units(frame) {
            match unit.first().map(|h| h & 0x1F) {
                Some(SLICE | IDR_SLICE) => {
                    slice = unit.get(..SLICE_HEADER).or(Some(unit));
                    break;
                }
                _ => self.parameter_set(unit),
            }
        }
        let mut out = Vec::new();
        let (count, resets) = slice
            .and_then(|s| self.count(s))
            .unwrap_or((self.last_count, false));
        if resets {
            self.drain(0, &mut out);
            self.group = self.group.saturating_add(1);
        }
        self.last_count = count;
        self.held.push(Held {
            group: self.group,
            count,
            decode,
        });
        self.free.push(decode);
        self.drain(self.window(), &mut out);
        out
    }

    /// Gives the frames still held, at the stream's end.
    pub fn finish(&mut self) -> Vec<(u64, u64)> {
        let mut out = Vec::new();
        self.drain(0, &mut out);
        out
    }

    /// Puts out frames until `keep` are held: the lowest order count first, at the earliest
    /// decode time no frame has taken yet.
    fn drain(&mut self, keep: usize, out: &mut Vec<(u64, u64)>) {
        while self.held.len() > keep {
            let first = self
                .held
                .iter()
                .enumerate()
                .min_by_key(|(_, h)| (h.group, h.count, h.decode))
                .map(|(i, _)| i);
            let earliest = self
                .free
                .iter()
                .enumerate()
                .min_by_key(|&(_, t)| *t)
                .map(|(i, _)| i);
            let (Some(i), Some(slot)) = (first, earliest) else {
                return;
            };
            let frame = self.held.swap_remove(i);
            out.push((frame.decode, self.free.swap_remove(slot)));
        }
    }

    /// The order count of the picture the slice `unit` starts, and whether it starts afresh.
    fn count(&mut self, unit: &[u8]) -> Option<(i64, bool)> {
        let pps_id = slice_pps_id(unit).ok()?;
        let pps = self.pps.iter().find(|p| p.pic_parameter_set_id == pps_id)?;
        let sps = self
            .sps
            .iter()
            .find(|s| s.seq_parameter_set_id == pps.seq_parameter_set_id)?;
        let slice = parse_slice_header(unit, sps, pps, &self.limits).ok()?;
        let counts = self.counts.next(sps, &slice).ok()?;
        let resets = slice.resets_counts();
        let count = if resets {
            counts.after_reset().picture()
        } else {
            counts.picture()
        };
        Some((i64::from(count), slice.idr || resets))
    }

    /// Keeps the parameter set `unit`, replacing the one of its ID; anything else is passed over.
    fn parameter_set(&mut self, unit: &[u8]) {
        match unit.first().map(|h| h & 0x1F) {
            Some(SPS) => {
                if let Ok(sps) = parse_sequence(unit, &self.limits) {
                    self.sps
                        .retain(|s| s.seq_parameter_set_id != sps.seq_parameter_set_id);
                    self.sps.push(sps);
                }
            }
            Some(PPS) => {
                let Ok((_, sps_id)) = picture_ids(unit) else {
                    return;
                };
                let Some(sps) = self.sps.iter().find(|s| s.seq_parameter_set_id == sps_id) else {
                    return;
                };
                if let Ok(pps) = parse_picture(unit, sps, &self.limits) {
                    self.pps
                        .retain(|p| p.pic_parameter_set_id != pps.pic_parameter_set_id);
                    self.pps.push(pps);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
