//! A picture's decoding ([`Worker`]): begun, its slice segments decoded, then what no segment
//! decoded concealed and the last rows filtered. On one thread the decoder does each as the
//! stream comes in; for the workers it gathers the picture's segments into one piece of work
//! first ([`Job`]).

use std::sync::Arc;

use pieria_core::{Error, Limits};
use pieria_headers::hevc::SliceHeader;
use pieria_headers::nal::rbsp;

use super::Shared;
use crate::finished::Picture;
use crate::layout::Layout;
use crate::picture::{Current, NO_SLICE, SliceInfo};
use crate::rows::Filters;
use crate::scratch::Scratch;
use crate::slice::{self, Carried, Refs, Segment};
use crate::tools::Tools;

/// What the segments of one slice share.
#[derive(Debug)]
pub(super) struct Slice {
    /// The header of the independent segment it starts with.
    pub(super) header: SliceHeader,
    pub(super) refs: Refs,
    /// What it leaves for the loop filters and for later pictures.
    pub(super) info: SliceInfo,
}

/// A slice segment of a picture.
#[derive(Debug, Clone, Copy)]
pub(super) struct Piece<'a> {
    pub(super) slice: &'a Slice,
    pub(super) nal: &'a [u8],
    pub(super) place: Place,
}

/// Where a slice segment lies.
#[derive(Debug, Clone, Copy)]
pub(super) struct Place {
    /// Where its data starts in the NAL unit, in bytes without emulation prevention.
    pub(super) start: usize,
    pub(super) dependent: bool,
    /// `slice_segment_address`.
    pub(super) address: u32,
}

/// A slice segment kept for a worker.
#[derive(Debug)]
pub(super) struct Kept {
    pub(super) slice: Arc<Slice>,
    pub(super) nal: Vec<u8>,
    pub(super) place: Place,
}

/// A picture to decode.
#[derive(Debug)]
pub(super) struct Job {
    pub(super) shared: Shared,
    pub(super) segments: Vec<Kept>,
    /// Where it goes.
    pub(super) picture: Arc<Picture>,
    /// The picture decoded before it, which lost blocks are concealed from.
    pub(super) last: Option<Arc<Picture>>,
    pub(super) limits: Limits,
    /// Its place in decoding order.
    pub(super) index: u64,
    /// For tests: its worker panics.
    #[cfg(test)]
    pub(super) panic: bool,
}

impl Job {
    /// About how many bytes its slices, their reference lists and their data hold.
    pub(super) fn held(&self) -> usize {
        let each = size_of::<Kept>() + size_of::<Slice>();
        let lists = |s: &Slice| -> usize { s.refs.lists.iter().map(Vec::capacity).sum() };
        let held = |s: &Kept| s.nal.len() + each + lists(&s.slice) * size_of::<Arc<Picture>>();
        self.segments.iter().map(held).sum()
    }
}

impl Drop for Job {
    /// A picture whose job goes without being decoded to its end, as when a worker stops or
    /// the queue is dropped with it waiting, is given up, so no thread waits for it forever.
    fn drop(&mut self) {
        self.picture.give_up();
    }
}

/// What decoding a picture, or several, found.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Found {
    pub(crate) damaged_slices: u64,
    pub(crate) concealed_blocks: u64,
}

impl Found {
    /// The findings of two together.
    pub(crate) fn plus(self, other: Self) -> Self {
        Self {
            damaged_slices: self.damaged_slices + other.damaged_slices,
            concealed_blocks: self.concealed_blocks + other.concealed_blocks,
        }
    }
}

/// A picture decoded.
#[derive(Debug, Default)]
pub(super) struct Done {
    /// Its place in decoding order.
    pub(super) index: u64,
    /// What [`Job::held`] gave.
    pub(super) held: usize,
    pub(super) found: Found,
    /// How often it used each coding tool, in debug builds.
    pub(super) tools: Tools,
}

/// What decodes pictures, one after another, and what it keeps between them.
#[derive(Debug, Default)]
pub(super) struct Worker {
    room: Current,
    scratch: Scratch,
    carried: Carried,
    /// What the picture being decoded has shown so far.
    pub(super) found: Found,
    tools: Tools,
}

impl Worker {
    /// Decodes `job` into its picture.
    pub(super) fn run(&mut self, job: &Job) -> Result<Done, Error> {
        #[cfg(test)]
        if job.panic {
            panic!("a worker stopping unexpectedly, for a test");
        }
        let last = job.last.as_deref();
        self.begin(&job.shared, &job.picture, last, &job.limits)?;
        for s in &job.segments {
            let piece = Piece {
                slice: &s.slice,
                nal: &s.nal,
                place: s.place,
            };
            self.segment(&job.shared, piece);
        }
        Ok(Done {
            held: job.held(),
            ..self.end(&job.shared, last, job.index)
        })
    }

    /// Begins `picture`; `last` is the picture decoded before it.
    pub(super) fn begin(
        &mut self,
        shared: &Shared,
        picture: &Arc<Picture>,
        last: Option<&Picture>,
        limits: &Limits,
    ) -> Result<(), Error> {
        // Lost blocks show the last picture's samples, or what theirs were before decoding.
        let grey = last.is_none_or(|l| !l.is_like(picture));
        self.carried = Carried::default();
        self.room
            .begin(&shared.layout, Arc::clone(picture), limits, grey)
    }

    /// Decodes a slice segment of the picture begun.
    pub(super) fn segment(&mut self, shared: &Shared, piece: Piece<'_>) {
        let Place {
            start,
            dependent,
            address,
        } = piece.place;
        if !dependent {
            self.carried.slice_index = self.room.slices.len() as u32;
            self.room.slices.push(piece.slice.info.clone());
        }
        let data = rbsp(piece.nal.get(2..).unwrap_or_default());
        let data = data.get(start.saturating_sub(2)..).unwrap_or_default();
        let segment = Segment {
            sps: &shared.sps,
            pps: &shared.pps,
            header: &piece.slice.header,
            dependent,
            address,
            layout: &shared.layout,
            refs: &piece.slice.refs,
            factors: shared.factors.as_deref(),
            poc: self.room.out.as_ref().map_or(0, |p| p.poc),
        };
        let done = slice::decode(
            segment,
            data,
            &mut self.room,
            &mut self.carried,
            &mut self.scratch,
            &mut self.tools,
        );
        if done.is_err() {
            self.found.damaged_slices += 1;
            self.carried.ended = None;
        }
    }

    /// Ends the picture begun, the one at `index` in decoding order, whose segments are all
    /// decoded: it is finished then.
    pub(super) fn end(&mut self, shared: &Shared, last: Option<&Picture>, index: u64) -> Done {
        let (pic, layout) = (&mut self.room, &*shared.layout);
        pic.cover(layout.height);
        let last = last.filter(|l| pic.out.as_ref().is_some_and(|p| l.is_like(p)));
        self.found.concealed_blocks += conceal(pic, layout, last);
        pic.rows.count_all();
        Filters {
            lay: layout,
            sps: &shared.sps,
            pps: &shared.pps,
            tools: &mut self.tools,
        }
        .run(pic);
        pic.out = None;
        Done {
            index,
            held: 0,
            found: std::mem::take(&mut self.found),
            tools: std::mem::take(&mut self.tools),
        }
    }
}

/// Fills the coding tree blocks of `pic` that no slice segment decoded with the samples at
/// their place in `from`, the last picture decoded, if it is given; else they stay grey. Gives
/// how many there were.
fn conceal(pic: &mut Current, layout: &Layout, from: Option<&Picture>) -> u64 {
    let mut count = 0;
    for rs in 0..layout.ctbs() {
        if pic.ctb_slice.get(rs) != Some(&NO_SLICE) {
            continue;
        }
        count += 1;
        let Some(from) = from else {
            continue;
        };
        from.wait_all();
        let size = 1usize << layout.ctb_log2;
        let (x, y) = (
            (rs % layout.ctbs_wide) * size,
            (rs / layout.ctbs_wide) * size,
        );
        for (c, to) in pic.planes.iter_mut().enumerate() {
            let src = from.view(c);
            let sub = usize::from(c > 0);
            let (px, py, n) = (x >> sub, y >> sub, size >> sub);
            let w = n.min(to.width.saturating_sub(px));
            for line in py..(py + n).min(to.height) {
                let at = to.at(px, line);
                to.samples.copy(at, src.samples, src.at(px, line), w);
            }
        }
    }
    count
}
