//! Decoding a frame whose header is read: its rows of macroblocks read, reconstructed and filtered in
//! turn, each handed on as soon as it is final, so that the frames predicted from it needn't wait
//! for the whole of it.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::boolean::{Bits, BoolDecoder, Mark};
use crate::frame::{Frame, LEAD, Segments, Unfinished};
use crate::header::Header;
use crate::loopfilter::{self, Strength};
use crate::modes::{Modes, Reader};
use crate::recon::Recon;
use crate::tokens::{Coefs, Edge, Tables};

/// A frame to decode, with all that takes.
#[derive(Debug)]
pub(crate) struct Job {
    pub(crate) h: Header,
    /// The frame's bytes, where its first partition is among them, and where its header ends.
    pub(crate) data: Vec<u8>,
    pub(crate) first: Range<usize>,
    pub(crate) mark: Mark,
    /// Where the partitions of coefficients are.
    pub(crate) parts: Vec<Range<usize>>,
    /// The last, golden and altref frames.
    pub(crate) refs: [Option<Arc<Frame>>; 3],
    pub(crate) segments: Arc<Segments>,
    pub(crate) frame: Arc<Frame>,
    pub(crate) rest: Unfinished,
    /// Where partitions read past their end are counted.
    pub(crate) overrun: Arc<AtomicU64>,
}

/// Makes every row of a frame final when the work on it ends, however it ends, so that no frame waits
/// for it for ever.
struct Finish<'a> {
    frame: &'a Frame,
    /// The map of segments the frame gives, if it does: another's may still be on its way.
    segments: Option<&'a Segments>,
    rest: Unfinished,
}

impl Drop for Finish<'_> {
    fn drop(&mut self) {
        if let Some(segments) = self.segments {
            segments.progress.reach(usize::MAX);
        }
        self.frame.finish(&mut self.rest);
    }
}

impl Job {
    /// Decodes the frame.
    pub(crate) fn run(self) {
        let mut finish = Finish {
            frame: &self.frame,
            segments: self.h.segment_probs.is_some().then_some(&*self.segments),
            rest: self.rest,
        };
        let part = |at: &Range<usize>| self.data.get(at.clone()).unwrap_or_default();
        let mut first = BoolDecoder::resume(part(&self.first), &self.mark);
        let mut parts: Vec<_> = self
            .parts
            .iter()
            .map(|at| BoolDecoder::new(part(at)))
            .collect();
        let refs = self.refs.each_ref().map(Option::as_deref);
        let work = Work {
            h: &self.h,
            refs,
            segments: &self.segments,
            frame: &self.frame,
        };
        work.run(&mut finish.rest, &mut first, &mut parts);
        let past = parts.iter().filter(|p| p.overrun()).count() as u64;
        let past = past + u64::from(first.overrun());
        self.overrun.fetch_add(past, Ordering::Relaxed);
    }
}

/// A frame to decode, from wherever its symbols come.
pub(crate) struct Work<'a> {
    pub(crate) h: &'a Header,
    pub(crate) refs: [Option<&'a Frame>; 3],
    pub(crate) segments: &'a Segments,
    pub(crate) frame: &'a Frame,
}

impl Work<'_> {
    /// Decodes the frame into `rest`, its modes read from `first` and its coefficients from `parts`,
    /// a row of macroblocks from each in turn.
    pub(crate) fn run<B: Bits>(&self, rest: &mut Unfinished, first: &mut B, parts: &mut [B]) {
        let h = self.h;
        let [columns, rows] = self.frame.size.mbs;
        let mut reader = Reader::new(h, self.frame.size.mbs, self.segments);
        let tables = Tables::new(&h.probs.coef);
        let mut above = vec![Edge::default(); columns];
        let mut modes = Modes::default();
        let mut coefs = Coefs::default();
        let mut strengths = vec![Strength::default(); columns];
        let levels = loopfilter::levels(h.filter.sharpness, h.key);
        let mut recon = Recon::new(self.frame, rest, self.refs, h.version);
        let count = parts.len().max(1);
        for row in 0..rows {
            let Some(bits) = parts.get_mut(row % count) else {
                return;
            };
            if h.segment_probs.is_none() && h.adjust.segmented {
                self.segments.progress.wait(row + 1);
            }
            reader.begin_row();
            let mut left = Edge::default();
            let each = above.iter_mut().zip(&mut strengths).enumerate();
            for (column, (above, strength)) in each {
                reader.read(first, [column, row], &mut modes);
                let second_order = modes.second_order();
                let mut any = false;
                if modes.skipped {
                    Coefs::skip((above, &mut left), second_order);
                } else {
                    let steps = h.steps.get(usize::from(modes.segment));
                    let steps = steps.copied().unwrap_or_default();
                    any = coefs.read(bits, &tables, (above, &mut left), &steps, second_order);
                }
                let (reference, by_mode) = (modes.reference, modes.filter_mode);
                *strength = Strength {
                    level: h
                        .adjust
                        .level(h.filter.level, modes.segment, reference, by_mode),
                    inner: any || !second_order,
                };
                recon.macroblock([column, row], &modes, &mut coefs);
            }
            if h.segment_probs.is_some() {
                self.segments.progress.reach(row + 1);
            }
            recon.keep_last();
            if h.filter.level > 0 {
                recon.filter(&strengths, (&levels, h.filter.simple), row == 0);
            }
            recon.hand_on(row + 1);
        }
    }
}

impl Recon<'_> {
    /// Filters the row of macroblocks just reconstructed, and what it changes of the one above.
    fn filter(&mut self, strengths: &[Strength], how: (&loopfilter::Levels, bool), first: bool) {
        let [b0, b1, b2] = self.base;
        let [y, u, v] = &mut *self.rest;
        let [s0, s1, s2] = [0, 1, 2].map(|i| self.frame.stride(i));
        let mut planes = [(&mut **y, b0, s0), (&mut **u, b1, s1), (&mut **v, b2, s2)];
        loopfilter::row(&mut planes, strengths, how, first);
    }

    /// Hands on what is final once `rows` rows are reconstructed and filtered.
    fn hand_on(&mut self, rows: usize) {
        self.frame.hand_on(self.rest, rows);
        self.base = [0, 1, 2].map(|i| LEAD * self.frame.stride(i));
    }
}
