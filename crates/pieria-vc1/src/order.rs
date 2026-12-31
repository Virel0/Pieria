//! The pictures' order (clause 5.4) and the frames they are decoded into: I and P pictures
//! are anchors, kept to predict from and given out when the next anchor comes; B pictures
//! predict from the two anchors around them and are given out before the later one. Anchors
//! are decoded on the calling thread; with worker threads B pictures are decoded on those,
//! as nothing predicts from them, and wait in a queue to go out in their turn
//! (`docs/decisions/threads.md`).

use std::collections::VecDeque;
use std::sync::Arc;

use pieria_core::Error;
use pieria_headers::vc1::{Coding, FrameCoding, PictureHeader, PictureType, Profile};

use crate::block::Escape;
use crate::decoder::{Decoder, Sink};
use crate::drive::Slice;
use crate::field::Motion;
use crate::frame::{Frame, Lines};
use crate::output::{Meta, Picture};
use crate::overlap::Rows;
use crate::pic::Pic;
use crate::state::{Mv, State};
use crate::tables::TABLES;
use crate::threaded::Workers;

mod fields;

/// One slice of a picture to decode: which of the picture's units holds it, where its
/// macroblock layer starts there, and the macroblock rows it spans.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Part {
    pub(crate) unit: usize,
    pub(crate) bit: usize,
    pub(crate) rows: (usize, usize),
}

/// One picture to decode, with all it needs.
#[derive(Debug)]
pub(crate) struct Work {
    pub(crate) coding: Coding,
    pub(crate) header: PictureHeader,
    /// The picture's units, and its slices in them.
    pub(crate) data: Vec<Vec<u8>>,
    pub(crate) parts: Vec<Part>,
    /// The anchor before the picture, and for a B picture the one after.
    pub(crate) fwd: Option<Arc<Frame>>,
    pub(crate) bwd: Option<Arc<Frame>>,
    /// The later anchor's vectors, for direct mode.
    pub(crate) colocated: Arc<Vec<Mv>>,
    /// The frame to fill.
    pub(crate) cur: Frame,
    /// What a frame coded as two fields needs besides.
    pub(crate) pair: Option<fields::Pair>,
    /// Whether only its luma is.
    pub(crate) luma_only: bool,
}

/// What decoding a picture uses besides, kept from one to the next.
#[derive(Debug, Default)]
pub(crate) struct Scratch {
    pub(crate) state: State,
    pub(crate) rows: Rows,
    /// A frame as its first field left it, for the second to predict from.
    pub(crate) first: Frame,
}

/// A decoded picture: its frame, the macroblocks concealed and the slices cut short.
pub(crate) type Done = (Frame, u32, u32);

/// Decodes one picture.
pub(crate) fn run(work: Work, scratch: &mut Scratch) -> Done {
    if work.pair.is_some() {
        return fields::run_pair(work, scratch);
    }
    let Work {
        coding,
        header,
        data,
        parts,
        fwd,
        bwd,
        colocated,
        mut cur,
        pair: _,
        luma_only,
    } = work;
    let (mb_w, mb_h) = coding.macroblocks();
    let (mb_w, mb_h) = (mb_w as usize, mb_h as usize);
    cur.interlaced = header.fcm != FrameCoding::Progressive;
    scratch.state.reset(mb_w, mb_h);
    scratch.rows.reset(mb_w);
    // Overlap smoothing (clause 8.5): never in B pictures; at high quantizers, or where an
    // Advanced profile I or BI picture's `CONDOVER` asks for it.
    let overlap = coding.overlap
        && header.kind != PictureType::B
        && (header.pquant >= 9
            || (coding.profile == Profile::Advanced
                && header.kind != PictureType::P
                && header.condover != 0));
    let slices: Vec<Slice<'_>> = parts
        .iter()
        .filter_map(|p| {
            Some(Slice {
                data: data.get(p.unit)?,
                bit: p.bit,
                rows: p.rows,
            })
        })
        .collect();
    let mut pic = Pic {
        bits: crate::bits::Bits::new(&[], 0),
        t: &TABLES,
        c: &coding,
        h: &header,
        st: &mut scratch.state,
        cur: &mut cur,
        lines: Lines::FRAME,
        luma_only,
        fwd: fwd.as_deref(),
        bwd: bwd.as_deref(),
        rows: &mut scratch.rows,
        esc: Escape::default(),
        slice_top: 0,
        overlap,
        rnd: i32::from(header.rounding),
        mb_w,
        mb_h,
        colocated: &colocated,
        field: None,
    };
    let (concealed, damaged) = pic.decode(&slices);
    (cur, concealed, damaged)
}

/// An anchor frame: an I or P picture, or a skipped one, kept to predict from.
#[derive(Debug, Clone)]
struct Anchor {
    frame: Arc<Frame>,
    meta: Meta,
    /// Whether a B picture may refer to it as its earlier anchor: not across a broken link.
    linked: bool,
    /// Whether its samples stand at half range (`RANGEREDFRM`).
    reduced: bool,
    /// The frame as it is shown, where intensity compensation by its own second field
    /// changed what later pictures predict from (clause 10.3.8).
    shown: Option<Arc<Frame>>,
    /// `REFDIST` of a frame coded as two fields.
    distance: u8,
}

/// A picture on its way out: decoded already, or being decoded by a worker.
#[derive(Debug)]
struct Leaving {
    meta: Meta,
    frame: Option<Arc<Frame>>,
    /// The number its worker reports it by.
    id: u64,
}

/// The anchors, the pictures waiting to go out, and the frames at rest.
#[derive(Debug, Default)]
pub(crate) struct Order {
    /// The anchor before the last, and the last.
    previous: Option<Anchor>,
    last: Option<Anchor>,
    /// Whether the last anchor waits to be given out.
    waiting: bool,
    /// The pictures to give out, in order.
    leaving: VecDeque<Leaving>,
    next_id: u64,
    /// Frames to decode into again.
    spare: Vec<Frame>,
    /// The last anchor's vectors, for direct mode (clauses 8.4.5.4 and 10.8.6.6).
    colocated: Arc<Vec<Mv>>,
    /// The last anchor's vectors by field, top then bottom, where it was coded as two fields.
    motion: Arc<[Motion; 2]>,
    scratch: Scratch,
    /// A picture's samples changed on their way out (range reduction or mapping).
    changed: Frame,
    pub(crate) workers: Option<Workers>,
}

impl Order {
    /// Notes a broken link: B pictures don't predict from the anchor before it.
    pub(crate) fn break_link(&mut self) {
        if let Some(last) = self.last.as_mut() {
            last.linked = false;
        }
    }

    /// A frame of `mb_w` by `mb_h` macroblocks to decode into.
    fn frame(&mut self, mb_w: usize, mb_h: usize, d: &pieria_core::Limits) -> Result<Frame, Error> {
        match self.spare.iter().position(|f| f.fits(mb_w, mb_h)) {
            Some(i) => Ok(self.spare.swap_remove(i)),
            None => Frame::new(mb_w, mb_h, d),
        }
    }

    /// Keeps a frame nothing refers to any more, to decode into again.
    fn recycle(&mut self, frame: Arc<Frame>) {
        if self.spare.len() < 4
            && let Ok(frame) = Arc::try_unwrap(frame)
        {
            self.spare.push(frame);
        }
    }
}

impl Decoder {
    /// Decodes a progressive or interlaced frame picture, in its place among the anchors;
    /// `data` are its units and the slices in them.
    pub(crate) fn picture(
        &mut self,
        coding: &Coding,
        header: PictureHeader,
        (data, parts): (Vec<Vec<u8>>, Vec<Part>),
        mut meta: Meta,
        out: &mut Sink<'_>,
    ) -> Result<(), Error> {
        let b = matches!(header.kind, PictureType::B | PictureType::Bi);
        let (mb_w, mb_h) = fields::buffer_macroblocks(coding);
        // What the picture predicts from: frames of its own size only.
        let usable = |a: &Option<Anchor>| a.clone().filter(|a| a.frame.fits(mb_w, mb_h));
        let order = &mut self.order;
        let (fwd, bwd) = if b {
            let linked = order.previous.clone().filter(|a| a.linked);
            (usable(&linked), usable(&order.last))
        } else {
            (usable(&order.last), None)
        };
        let missing = match header.kind {
            PictureType::I => false,
            PictureType::Bi => order.last.is_none(),
            PictureType::P | PictureType::Skipped => fwd.is_none(),
            PictureType::B => fwd.is_none() || bwd.is_none(),
        };
        if missing {
            self.stats.skipped += 1;
            return Ok(());
        }
        if !b {
            self.put_out_anchor();
        }
        if header.kind == PictureType::Skipped {
            // A copy of its anchor (clause 8.3.1), with no motion.
            let order = &mut self.order;
            if let Some(last) = order.last.clone() {
                order.previous = Some(last.clone());
                order.last = Some(Anchor { meta, ..last });
                order.waiting = true;
                order.colocated = Arc::default();
                order.motion = Arc::default();
            }
            return self.drain(out, false);
        }
        // The anchor put out may change once nothing else holds it.
        self.drain(out, false)?;
        let fwd = self.prepared(&header, fwd, b, meta.range_reduced);
        let cur = self.order.frame(mb_w, mb_h, &self.limits)?;
        let work = Work {
            coding: *coding,
            header,
            data,
            parts,
            fwd: fwd.map(|a| a.frame),
            bwd: bwd.map(|a| a.frame),
            colocated: Arc::clone(&self.order.colocated),
            cur,
            pair: None,
            luma_only: self.luma_only,
        };
        self.stats.pictures += 1;
        if b {
            self.send_b(work, meta)?;
        } else {
            let kind = work.header.kind;
            let interlaced = work.header.fcm == FrameCoding::FrameInterlace;
            let (frame, concealed, damaged) = run(work, &mut self.order.scratch);
            self.count(concealed, damaged);
            meta.concealed = concealed;
            self.keep_motion(coding, kind, interlaced);
            self.keep_anchor(Anchor {
                frame: Arc::new(frame),
                meta,
                linked: true,
                reduced: meta.range_reduced,
                shown: None,
                distance: 0,
            });
        }
        self.drain(out, false)
    }

    /// Decodes a B picture, here or on a worker: nothing predicts from it, so a worker may
    /// decode it while the next anchor is.
    fn send_b(&mut self, work: Work, meta: Meta) -> Result<(), Error> {
        let id = self.order.next_id;
        self.order.next_id += 1;
        let mut leaving = Leaving {
            meta,
            frame: None,
            id,
        };
        let work = match self.order.workers.as_mut() {
            Some(workers) => workers.submit(id, work)?,
            None => Some(work),
        };
        if let Some(work) = work {
            let (frame, concealed, damaged) = run(work, &mut self.order.scratch);
            self.count(concealed, damaged);
            leaving.meta.concealed = concealed;
            leaving.frame = Some(Arc::new(frame));
        }
        self.order.leaving.push_back(leaving);
        Ok(())
    }

    /// Makes `anchor` the last anchor, which waits to be given out.
    fn keep_anchor(&mut self, anchor: Anchor) {
        let order = &mut self.order;
        if let Some(old) = order.previous.take() {
            order.recycle(old.frame);
        }
        order.previous = order.last.take();
        order.last = Some(anchor);
        order.waiting = true;
    }

    /// Counts what decoding a picture found.
    fn count(&mut self, concealed: u32, damaged: u32) {
        self.stats.concealed += u64::from(concealed);
        self.stats.damaged_slices += u64::from(damaged);
    }

    /// The anchor a P or B picture predicts forward from, readied: brought to the picture's
    /// range (clause 8.3.4.11), then remapped where a P picture signals intensity
    /// compensation (8.3.8). The anchor has gone out by now, and the B pictures after predict
    /// from it as changed; those before, still being decoded, keep it as it was.
    fn prepared(
        &mut self,
        header: &PictureHeader,
        fwd: Option<Anchor>,
        b: bool,
        reduced: bool,
    ) -> Option<Anchor> {
        let fwd = fwd?;
        let intensity = header.intensity.filter(|_| header.kind == PictureType::P);
        if fwd.reduced == reduced && intensity.is_none() {
            return Some(fwd);
        }
        // Held no longer: a frame nobody else holds is changed in place, not copied.
        drop(fwd);
        let slot = if b {
            &mut self.order.previous
        } else {
            &mut self.order.last
        };
        let anchor = slot.as_mut()?;
        let frame = Arc::make_mut(&mut anchor.frame);
        if anchor.reduced != reduced {
            crate::range::match_range(frame, reduced);
            anchor.reduced = reduced;
        }
        if let Some((scale, shift)) = intensity {
            crate::range::intensity(frame, scale, shift);
        }
        Some(anchor.clone())
    }

    /// Keeps the vectors of the anchor just decoded, for the direct mode of the B pictures
    /// before it (clauses 8.4.5.4 and 10.8.6.6): each macroblock's four, which for a
    /// progressive anchor are all the one its blocks' vectors give.
    fn keep_motion(&mut self, coding: &Coding, kind: PictureType, interlaced: bool) {
        self.order.motion = Arc::default();
        if kind != PictureType::P {
            self.order.colocated = Arc::default();
            return;
        }
        let state = &self.order.scratch.state;
        let (w, h) = (state.mb_w, state.mb_h);
        let main = coding.profile == Profile::Main;
        let mut kept = vec![Mv::default(); w * h * 4];
        for mby in 0..h {
            for mbx in 0..w {
                let mut mvs = [Mv::default(); 4];
                let place = |blk: usize| (mby * 2 + (blk >> 1)) * w * 2 + mbx * 2 + (blk & 1);
                for (blk, m) in mvs.iter_mut().enumerate() {
                    *m = state.mv.get(place(blk)).copied().unwrap_or_default();
                }
                if !interlaced {
                    let (mut x, mut y) = crate::p_mb::four_mv_chroma(&mvs).unwrap_or((0, 0));
                    if main {
                        // Figure 68.
                        let one = |v: i32, at: usize, count: usize| {
                            let pos = (at as i32 * 8) + (v >> 2);
                            if pos < -8 {
                                v - (pos + 8) * 4
                            } else if pos > count as i32 * 8 {
                                v - (pos - count as i32 * 8) * 4
                            } else {
                                v
                            }
                        };
                        x = one(x, mbx, w);
                        y = one(y, mby, h);
                    }
                    mvs = [Mv {
                        x: x as i16,
                        y: y as i16,
                        ..Mv::default()
                    }; 4];
                }
                for (blk, m) in mvs.into_iter().enumerate() {
                    if let Some(slot) = kept.get_mut(place(blk)) {
                        // An intra macroblock's vectors count as zero (clause 10.8.6.6).
                        *slot = if m.intra { Mv::default() } else { m };
                    }
                }
            }
        }
        self.order.colocated = Arc::new(kept);
    }

    /// Puts the last anchor among the pictures to give out, if it waits.
    fn put_out_anchor(&mut self) {
        let order = &mut self.order;
        if let Some(last) = &order.last
            && std::mem::take(&mut order.waiting)
        {
            order.leaving.push_back(Leaving {
                meta: last.meta,
                frame: Some(Arc::clone(last.shown.as_ref().unwrap_or(&last.frame))),
                id: u64::MAX,
            });
        }
    }

    /// Gives out the pictures that are ready, in order; with `all`, every one, waiting for
    /// the workers. A picture in the queue beyond what the workers can be at is waited for.
    pub(crate) fn drain(&mut self, out: &mut Sink<'_>, all: bool) -> Result<(), Error> {
        loop {
            let Some(first) = self.order.leaving.front() else {
                return Ok(());
            };
            if first.frame.is_none() {
                let busy = self
                    .order
                    .leaving
                    .iter()
                    .filter(|l| l.frame.is_none())
                    .count();
                let Some(workers) = self.order.workers.as_mut() else {
                    return Err(Error::Thread);
                };
                let wait = all || busy > workers.count();
                let Some((id, (frame, concealed, damaged))) = workers.collect(wait)? else {
                    return Ok(());
                };
                self.count(concealed, damaged);
                if let Some(l) = self.order.leaving.iter_mut().find(|l| l.id == id) {
                    l.meta.concealed = concealed;
                    l.frame = Some(Arc::new(frame));
                }
                continue;
            }
            let Some(leaving) = self.order.leaving.pop_front() else {
                return Ok(());
            };
            if let Some(frame) = leaving.frame {
                self.emit(&frame, &leaving.meta, out);
                self.order.recycle(frame);
            }
        }
    }

    /// Ends the stream: gives out every picture left.
    pub(crate) fn end(&mut self, out: &mut Sink<'_>) -> Result<(), Error> {
        self.put_out_anchor();
        self.drain(out, true)
    }

    /// Gives a picture out.
    fn emit(&mut self, frame: &Frame, meta: &Meta, out: &mut Sink<'_>) {
        self.stats.frames += 1;
        let mut meta = *meta;
        let range_map = std::mem::take(&mut meta.range_map);
        if !self.unmapped {
            meta.range_map = range_map;
        }
        let changed = crate::range::on_the_way_out(frame, &meta, &mut self.order.changed);
        let source = if changed { &self.order.changed } else { frame };
        let planes = [source.plane(0).0, source.plane(1).0, source.plane(2).0];
        out(&Picture::new(&meta, range_map, planes, frame));
    }
}
