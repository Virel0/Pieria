//! The bit reservoir: each frame's main data starts as far back in the earlier frames' unused
//! main data bytes as `main_data_begin` reaches, and runs on into its own. A frame is handed out
//! once no later frame's data can reach its bytes.

use std::collections::VecDeque;

use pieria_core::Error;

/// A frame whose main data bytes may still be written.
#[derive(Debug)]
struct Pending {
    bytes: Vec<u8>,
    /// Where its main data area starts in the main data's bytes, and its header and side
    /// information's length.
    area: usize,
    head: usize,
}

/// Places frames' main data in the reservoir and hands out finished frames.
#[derive(Debug)]
pub(crate) struct Packer {
    /// The most bytes `main_data_begin` reaches back.
    reach: usize,
    pending: VecDeque<Pending>,
    /// Where the next frame's main data area starts, counting every area so far.
    end: usize,
    /// Where the unused bytes start.
    free: usize,
    /// Frames' buffers to reuse.
    spare: Vec<Vec<u8>>,
}

impl Packer {
    /// A reservoir reaching back `reach` bytes.
    pub(crate) fn new(reach: usize) -> Self {
        Self {
            reach,
            pending: VecDeque::new(),
            end: 0,
            free: 0,
            spare: Vec::new(),
        }
    }

    /// The bytes before the next frame's own the next frame can use: its `main_data_begin`.
    pub(crate) fn available(&self) -> usize {
        (self.end - self.free).min(self.reach)
    }

    /// Adds a frame of header and side information `head` and a main data area of `area` bytes,
    /// whose main data `data` starts [`Packer::available`] bytes back; calls `each` with every
    /// frame it finishes.
    pub(crate) fn push(
        &mut self,
        head: &[u8],
        area: usize,
        data: &[u8],
        each: &mut impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let begin = self.available();
        let mut bytes = self.spare.pop().unwrap_or_default();
        bytes.clear();
        bytes.extend_from_slice(head);
        bytes.resize(head.len() + area, 0);
        self.pending.push_back(Pending {
            bytes,
            area: self.end,
            head: head.len(),
        });
        let start = self.end - begin;
        self.end += area;
        // Copy the data into the areas it falls in.
        let mut at = start;
        let mut rest = data;
        for p in &mut self.pending {
            if rest.is_empty() {
                break;
            }
            let len = p.bytes.len() - p.head;
            if at >= p.area + len {
                continue;
            }
            let from = p.head + (at - p.area);
            let take = rest.len().min(p.bytes.len() - from);
            if let Some(slot) = p.bytes.get_mut(from..from + take) {
                slot.copy_from_slice(rest.get(..take).unwrap_or_default());
            }
            rest = rest.get(take..).unwrap_or_default();
            at += take;
        }
        if !rest.is_empty() {
            return Err(Error::Invalid {
                at: 0,
                what: "MP3 main data longer than the reservoir and frame hold",
            });
        }
        self.free = start + data.len();
        let done = self.free.max(self.end.saturating_sub(self.reach));
        while let Some(p) = self.pending.front() {
            if p.area + p.bytes.len() - p.head > done {
                break;
            }
            if let Some(p) = self.pending.pop_front() {
                each(&p.bytes)?;
                self.spare.push(p.bytes);
            }
        }
        Ok(())
    }

    /// Hands out every frame left.
    pub(crate) fn finish(
        &mut self,
        each: &mut impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        while let Some(p) = self.pending.pop_front() {
            each(&p.bytes)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_starts_back_in_earlier_frames_and_frames_come_out_in_order() {
        let mut p = Packer::new(511);
        let mut out: Vec<Vec<u8>> = Vec::new();
        let mut each = |f: &[u8]| {
            out.push(f.to_vec());
            Ok(())
        };
        assert_eq!(p.available(), 0);
        p.push(&[0xA0], 10, &[1, 2, 3], &mut each).unwrap();
        assert_eq!(p.available(), 7);
        // 12 bytes: the 7 left in the first frame, then 5 of the second's own 10.
        p.push(&[0xB0], 10, &[4; 12], &mut each).unwrap();
        assert_eq!(p.available(), 5);
        p.push(&[0xC0], 10, &[5; 15], &mut each).unwrap();
        p.finish(&mut each).unwrap();
        assert_eq!(out.len(), 3);
        assert_eq!(out[0], [0xA0, 1, 2, 3, 4, 4, 4, 4, 4, 4, 4]);
        assert_eq!(out[1], [0xB0, 4, 4, 4, 4, 4, 5, 5, 5, 5, 5]);
        assert_eq!(out[2], [0xC0, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5]);
    }

    #[test]
    fn bytes_out_of_reach_are_left_empty() {
        let mut p = Packer::new(4);
        let mut out: Vec<Vec<u8>> = Vec::new();
        let mut each = |f: &[u8]| {
            out.push(f.to_vec());
            Ok(())
        };
        p.push(&[0xA0], 10, &[1], &mut each).unwrap();
        assert_eq!(p.available(), 4);
        assert!(p.push(&[0xB0], 2, &[7; 7], &mut each).is_err());
        let mut p = Packer::new(4);
        p.push(&[0xA0], 10, &[1], &mut each).unwrap();
        p.push(&[0xB0], 2, &[7; 6], &mut each).unwrap();
        p.finish(&mut each).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], [0xA0, 1, 0, 0, 0, 0, 0, 7, 7, 7, 7]);
        assert_eq!(out[1], [0xB0, 7, 7]);
    }
}
