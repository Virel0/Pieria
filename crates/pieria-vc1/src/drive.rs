//! Decoding one picture's macroblock rows: each slice's rows in turn, the overlap smoothing
//! of each row, concealment of what damage hides, and the loop filter once all are in.

use pieria_headers::vc1::{FrameCoding, PictureType};

use crate::block::{Damaged, Escape};
use crate::deblock;
use crate::pic::Pic;

/// One slice of a picture: where its macroblock layer starts in its data, and the rows it
/// spans.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Slice<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) bit: usize,
    pub(crate) rows: (usize, usize),
}

impl<'a> Pic<'a> {
    /// Decodes the picture's `slices`, in order, and filters it. Returns how many macroblocks
    /// were concealed and how many slices were cut short.
    pub(crate) fn decode(&mut self, slices: &[Slice<'a>]) -> (u32, u32) {
        let mut damaged = 0;
        let conservative = self.h.pquant < 8 || self.h.dquant.in_frame;
        for slice in slices {
            self.bits = crate::bits::Bits::new(slice.data, slice.bit);
            self.esc = Escape::new(conservative);
            self.slice_top = slice.rows.0;
            if self.slice(slice.rows).is_err() {
                damaged += 1;
            }
        }
        let concealed = self.conceal();
        self.filter_rows(self.mb_h);
        (concealed, damaged)
    }

    /// Runs the loop filter over the rows whose samples it can take by now, the first `ready`
    /// being decoded and smoothed: each needs the row below. Rows are filtered while the
    /// processor's caches still hold them.
    fn filter_rows(&mut self, ready: usize) {
        if !self.c.loop_filter {
            return;
        }
        let st = &mut *self.st;
        let b_field = self.field.is_some() && self.h.kind == PictureType::B;
        let filter = deblock::Picture {
            mbs: &st.mbs,
            mv: &st.mv,
            mb_w: self.mb_w,
            mb_h: self.mb_h,
            lines: self.lines,
            pquant: i32::from(self.h.pquant),
            by_block: self.h.kind == PictureType::P || b_field,
            between_all: b_field,
            luma_only: self.luma_only,
        };
        while st.filtered + 1 < ready || (st.filtered < ready && ready == self.mb_h) {
            if self.h.fcm == FrameCoding::FrameInterlace {
                filter.filter_interlaced_row(self.cur, st.filtered, &mut st.masks);
            } else {
                filter.filter_row(self.cur, st.filtered, &mut st.masks);
            }
            st.filtered += 1;
        }
    }

    /// Decodes the macroblock rows `rows` of one slice.
    fn slice(&mut self, rows: (usize, usize)) -> Result<(), Damaged> {
        let mut result = Ok(());
        let mut last = None;
        for mby in rows.0..rows.1.min(self.mb_h) {
            for mbx in 0..self.mb_w {
                result = self.macroblock(mbx, mby);
                if result.is_ok() && self.bits.overrun() {
                    result = Err(Damaged);
                }
                if result.is_err() {
                    // What was read of a macroblock cut short doesn't count.
                    self.st.cut_short = true;
                    if let Some(mb) = self.mb_mut(mbx, mby) {
                        mb.decoded = false;
                        mb.intra = 0;
                    }
                    break;
                }
            }
            self.end_row(mby);
            last = Some(mby);
            if result.is_err() {
                break;
            }
            // With no row missing before it this one is in. Its samples aren't yet where the
            // next one's may still smooth them.
            if self.st.ready == mby {
                self.st.ready = mby + 1;
                self.filter_rows(mby + usize::from(!self.overlap));
            }
            if self.c.sync_marker
                && self.h.kind != PictureType::B
                && self.h.kind != PictureType::Bi
                && mby + 1 < self.mb_h
                && !self.bits.bit()
            {
                // A sync marker and its payload (clause 8.8): the rows after it start afresh.
                self.bits.align();
                let payload = if self.bits.read(24) == 0xAA { 5 } else { 11 };
                self.bits.skip(payload * 8);
                self.slice_top = mby + 1;
                // The rows before are done with: nothing below smooths into them.
                self.flush_row(mby);
                last = None;
            }
        }
        if let Some(mby) = last {
            self.flush_row(mby);
        }
        result
    }

    /// Writes row `mby`'s intra blocks, held back for overlap smoothing, to the frame.
    fn flush_row(&mut self, mby: usize) {
        if self.overlap {
            let w = self.mb_w;
            let mbs = self.st.mbs.get(mby * w..mby * w + w).unwrap_or_default();
            self.rows.flush(mbs, self.cur, self.lines, mby);
        }
    }

    /// Smooths row `mby`'s intra blocks, once the row is decoded.
    fn end_row(&mut self, mby: usize) {
        if !self.overlap {
            return;
        }
        let w = self.mb_w;
        let (before, from) = self.st.mbs.split_at(mby * w);
        let row = from.get(..w).unwrap_or_default();
        let above = (mby > self.slice_top).then(|| before.get((mby - 1) * w..).unwrap_or_default());
        let across = self.h.fcm != FrameCoding::FrameInterlace;
        self.rows
            .finish_row(row, above, self.cur, self.lines, mby, across);
    }

    /// Decodes one macroblock, by the picture's kind.
    #[inline]
    fn macroblock(&mut self, mbx: usize, mby: usize) -> Result<(), Damaged> {
        match (self.h.fcm, self.h.kind) {
            (FrameCoding::Progressive, PictureType::I | PictureType::Bi) => self.intra_mb(mbx, mby),
            (FrameCoding::Progressive, PictureType::P) => self.p_mb(mbx, mby),
            (FrameCoding::Progressive, PictureType::B) => self.b_mb(mbx, mby),
            (FrameCoding::FrameInterlace, PictureType::I | PictureType::Bi) => {
                self.frame_intra_mb(mbx, mby)
            }
            (FrameCoding::FrameInterlace, PictureType::P) => self.frame_p_mb(mbx, mby),
            (FrameCoding::FrameInterlace, PictureType::B) => self.frame_b_mb(mbx, mby),
            (FrameCoding::FieldInterlace, PictureType::I | PictureType::Bi) => {
                self.intra_mb(mbx, mby)
            }
            (FrameCoding::FieldInterlace, PictureType::P) => self.field_p_mb(mbx, mby),
            (FrameCoding::FieldInterlace, PictureType::B) => self.field_b_mb(mbx, mby),
            _ => Err(Damaged),
        }
    }

    /// Fills the macroblocks no slice decoded: with the samples at their place in the anchor
    /// before, or mid-grey where there is none. Returns how many.
    fn conceal(&mut self) -> u32 {
        let mut count = 0;
        for mby in 0..self.mb_h {
            for mbx in 0..self.mb_w {
                if self
                    .st
                    .mbs
                    .get(mby * self.mb_w + mbx)
                    .is_some_and(|m| m.decoded)
                {
                    continue;
                }
                count += 1;
                for plane in 0..3 {
                    let size = if plane == 0 { 16 } else { 8 };
                    let stride = self.cur.stride.get(plane).copied().unwrap_or(0);
                    for line in 0..size {
                        let start = self.lines.at(mby * size + line, stride) + mbx * size;
                        let source = self
                            .fwd
                            .and_then(|f| f.plane(plane).0.get(start..start + size));
                        let Some(out) = self.cur.plane_mut(plane).0.get_mut(start..start + size)
                        else {
                            continue;
                        };
                        match source {
                            Some(s) => out.copy_from_slice(s),
                            None => out.fill(128),
                        }
                    }
                }
            }
        }
        count
    }
}
