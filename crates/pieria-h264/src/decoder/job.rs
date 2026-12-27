//! A picture's decoding as one piece of work, on the calling thread or on a worker: its slices'
//! data and reference lists, gathered as the stream came in, decoded into a picture's grids,
//! then concealed where no slice reached, deblocked and published as its rows are finished.

use std::sync::{Arc, PoisonError};

use pieria_core::{Error, Limits};
use pieria_headers::h264::{Pps, SliceHeader, SliceKind as HeaderKind, Sps, Structure};
use pieria_headers::nal::rbsp;

use crate::bits::Bits;
use crate::frame::{Frame, Pool, Whole};
use crate::inter;
use crate::picture::{Current, Kind, Motion, Planes};
use crate::recon::Coeffs;
use crate::rows::Rows;
use crate::sample::{Kept, at_depth};
use crate::slice::{self, RefPic, Slice, SliceKind};
use crate::store::Stored;
use crate::transform::LevelScales;
use crate::weights::{Settled, Weights};

/// A slice of the picture: its NAL unit, header, and the pictures its lists name, each the
/// frame or field of a frame store, with whether it is a long-term reference.
#[derive(Debug)]
pub(crate) struct SliceJob {
    pub(crate) nal: Vec<u8>,
    pub(crate) header: SliceHeader,
    pub(crate) refs: [Vec<(Stored, Structure, bool)>; 2],
}

/// A picture to decode.
#[derive(Debug)]
pub(crate) struct Job {
    pub(crate) sps: Arc<Sps>,
    pub(crate) pps: Arc<Pps>,
    /// Its `PicOrderCnt()`, and its top and bottom fields' counts (the same in a field).
    pub(crate) poc: i32,
    pub(crate) pocs: [i32; 2],
    /// Whether it is a frame or a field.
    pub(crate) structure: Structure,
    pub(crate) scales: Box<LevelScales>,
    pub(crate) slices: Vec<SliceJob>,
    /// Where it goes.
    pub(crate) frame: Arc<Frame>,
    /// The last reference picture decoded before it, which concealment copies from: the
    /// frame, or the field of the picture's parity.
    pub(crate) conceal_from: Option<(Stored, Structure)>,
    /// Whether other threads read its rows as they are finished.
    pub(crate) shared: bool,
    pub(crate) limits: Limits,
    /// Its place in decoding order.
    pub(crate) index: u64,
    /// For tests: its worker panics.
    #[cfg(test)]
    pub(crate) panic: bool,
}

impl Drop for Job {
    /// A picture whose job goes without being decoded, as when every worker has stopped and
    /// the queue is dropped with it waiting, is given up, so no thread waits for it forever.
    fn drop(&mut self) {
        self.frame.give_up();
    }
}

/// What decoding a picture found.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Done {
    /// The picture's place in decoding order.
    pub(crate) index: u64,
    pub(crate) damaged_slices: u64,
    pub(crate) concealed_macroblocks: u64,
}

impl Done {
    /// The findings of two pictures together.
    pub(crate) fn plus(self, other: Self) -> Self {
        Self {
            index: self.index.max(other.index),
            damaged_slices: self.damaged_slices + other.damaged_slices,
            concealed_macroblocks: self.concealed_macroblocks + other.concealed_macroblocks,
        }
    }
}

/// What a thread keeps between the pictures it decodes: the grids of the pictures being
/// decoded, one for frames and one for fields at most, and a macroblock's coefficients.
#[derive(Debug, Default)]
pub(crate) struct Worker {
    currents: Vec<Current>,
    coeffs: Box<Coeffs>,
}

/// Says every row of a picture is published when its decoding ends, finished or not, so no
/// thread waits for it forever, even if decoding stopped unexpectedly.
struct Release<'a>(&'a Frame);

impl Drop for Release<'_> {
    fn drop(&mut self) {
        self.0.give_up();
    }
}

impl Worker {
    /// Decodes `job` into its frame; spare buffers come from `pool`.
    pub(crate) fn run(&mut self, job: &Job, pool: &Pool) -> Result<Done, Error> {
        at_depth!(job.frame.bits, S => self.decode::<S>(job, pool))
    }

    /// [`Worker::run`] for a picture of samples `S`.
    fn decode<S: Kept>(&mut self, job: &Job, pool: &Pool) -> Result<Done, Error> {
        let frame = &*job.frame;
        let _release = Release(frame);
        #[cfg(test)]
        if job.panic {
            panic!("a worker stopping unexpectedly, for a test");
        }
        let (mbs_x, mbs_y) = (frame.mbs_x, frame.mbs_y);
        let fits = |c: &Current| (c.mbs_x, c.mbs_y, c.bits) == (mbs_x, mbs_y, S::BITS);
        let at = match self.currents.iter().position(fits) {
            Some(at) => at,
            None => {
                // A stream of frames and fields keeps the grids of both; a new size (or a
                // third) replaces the oldest.
                if self.currents.len() >= 2 {
                    self.currents.remove(0);
                }
                self.currents
                    .push(Current::of::<S>(mbs_x, mbs_y, &job.limits)?);
                self.currents.len() - 1
            }
        };
        let Some(pic) = self.currents.get_mut(at) else {
            return Ok(Done::default());
        };
        if job.shared {
            // It is decoded where other threads read it, each row handed on as it is finished.
            pic.planes.lend(mbs_x, mbs_y, frame.lend::<S>());
        } else if S::planes(&pic.planes).iter().any(|p| p.is_empty()) {
            (pic.planes, pic.motion) = buffers::<S>(frame, pool, &job.limits)?;
        }
        let mbaff = job.sps.mb_adaptive_frame_field && job.structure == Structure::Frame;
        pic.reset(mbaff);
        let mut done = Done {
            index: job.index,
            ..Done::default()
        };
        let mut rows = Rows::new(pic, job.shared.then_some(frame));
        for (num, s) in (1..).zip(&job.slices) {
            if decode_slice::<S>(job, s, num, pic, &mut self.coeffs, &mut rows) {
                done.damaged_slices += 1;
                // A block that broke off may have left levels its macroblock never cleared.
                *self.coeffs = Coeffs::default();
            }
        }
        done.concealed_macroblocks = conceal::<S>(pic, job.conceal_from.as_ref());
        rows.finish(pic);
        if job.shared {
            // Only the frame holds them now, and gives their buffers back when it goes.
            pic.planes = Planes::default();
        } else {
            let whole = (
                std::mem::take(&mut pic.planes),
                std::mem::take(&mut pic.motion),
            );
            frame.publish_whole(whole);
        }
        Ok(done)
    }
}

/// The planes and motion of a picture no longer needed of the size and samples of `frame`, from
/// `pool`, or new ones.
fn buffers<S: Kept>(frame: &Frame, pool: &Pool, limits: &Limits) -> Result<Whole, Error> {
    let mut spare = pool.lock().unwrap_or_else(PoisonError::into_inner);
    // The pool holds pictures of one depth.
    let same =
        |(planes, _): &Whole| planes.width == frame.width() && planes.height == frame.height();
    if let Some(i) = spare.wholes.iter().position(same) {
        return Ok(spare.wholes.swap_remove(i));
    }
    drop(spare);
    let (mbs_x, mbs_y) = (frame.mbs_x, frame.mbs_y);
    Ok((
        Planes::new(mbs_x, mbs_y, S::default(), limits)?,
        Motion::new(mbs_x * mbs_y, limits)?,
    ))
}

/// Decodes slice `s`, the `num`-th of the picture. Says whether its data broke off.
fn decode_slice<S: Kept>(
    job: &Job,
    s: &SliceJob,
    num: u32,
    pic: &mut Current,
    coeffs: &mut Coeffs,
    rows: &mut Rows<'_>,
) -> bool {
    let refs = s.refs.each_ref().map(|list| {
        list.iter()
            .map(|(frame, structure, long_term)| RefPic {
                frame,
                structure: *structure,
                poc: frame.poc(*structure),
                long_term: *long_term,
            })
            .collect()
    });
    let mut ctx = slice_context(job, &s.header, num, refs);
    let data = rbsp(s.nal.get(1..).unwrap_or_default());
    let start = usize::try_from(s.header.header_bits.saturating_sub(8)).unwrap_or(usize::MAX);
    let bits = Bits::new(&data, start);
    let first = s.header.first_mb_in_slice as usize;
    let (_, result) = if job.pps.entropy_coding_mode {
        slice::cabac::<S>(&mut ctx, pic, coeffs, bits, (first, rows))
    } else {
        slice::cavlc::<S>(&mut ctx, pic, coeffs, bits, (first, rows))
    };
    result.is_err()
}

/// What a slice with header `h`, the `num`-th of `job`'s picture, shares among its
/// macroblocks.
fn slice_context<'a>(
    job: &'a Job,
    h: &SliceHeader,
    num: u32,
    refs: [Vec<RefPic<'a>>; 2],
) -> Slice<'a> {
    let kind = match h.kind() {
        HeaderKind::P | HeaderKind::Sp => SliceKind::P,
        HeaderKind::B => SliceKind::B,
        _ => SliceKind::I,
    };
    let weights = match (kind, &h.pred_weight_table) {
        (SliceKind::P | SliceKind::B, Some(table)) => Weights::Explicit(table.clone()),
        (SliceKind::B, None) if job.pps.weighted_bipred_idc == 2 => Weights::Implicit,
        _ => Weights::Default,
    };
    let qp = 26 + i32::from(job.pps.pic_init_qp_minus26) + i32::from(h.slice_qp_delta);
    let settled = Settled::new(&weights, &refs, job.poc);
    Slice {
        kind,
        num,
        qp,
        slice_qp: qp,
        cabac_init_idc: h.cabac_init_idc,
        constrained_intra: job.pps.constrained_intra_pred,
        transform_8x8_mode: job.pps.transform_8x8_mode,
        direct_8x8_inference: job.sps.direct_8x8_inference,
        direct_spatial: h.direct_spatial_mv_pred,
        chroma_offsets: [
            job.pps.chroma_qp_index_offset,
            job.pps.second_chroma_qp_index_offset,
        ],
        filter: (
            h.disable_deblocking_filter_idc,
            h.slice_alpha_c0_offset_div2.saturating_mul(2),
            h.slice_beta_offset_div2.saturating_mul(2),
        ),
        scales: &job.scales,
        refs,
        weights,
        settled,
        poc: job.poc,
        pocs: job.pocs,
        structure: job.structure,
        mb_parity: None,
    }
}

/// Conceals every macroblock of `pic` no slice decoded: its samples from the same place in
/// `source`, the last reference picture, or mid-grey without one. Gives how many there were.
fn conceal<S: Kept>(pic: &mut Current, source: Option<&(Stored, Structure)>) -> u64 {
    let mut count = 0;
    let from = source.map(|(s, structure)| s.view(*structure));
    for mb in 0..pic.mbs.len() {
        if pic.mb(mb).kind != Kind::None {
            continue;
        }
        if count == 0
            && let Some(v) = from
        {
            v.wait_all();
        }
        count += 1;
        if pic.mbaff {
            // A pair whose other macroblock was decoded keeps its kind, frame or field, so the
            // two cover the pair; a pair neither decoded is concealed as frame macroblocks.
            let w = pic.mbs_x;
            let other = if (mb / w).is_multiple_of(2) {
                mb + w
            } else {
                mb - w
            };
            let o = pic.mb(other);
            let field = o.kind != Kind::None && o.field;
            if let Some(m) = pic.mbs.get_mut(mb) {
                m.field = field;
            }
        }
        inter::no_motion(pic, mb);
        pic.enter(mb);
        let w = pic.planes.width;
        // Where the macroblock's lines are: a field macroblock's are its field's.
        let places = [pic.place(mb, w, 16), pic.place(mb, w / 2, 8)];
        for comp in 0..3 {
            let ((first, step), n) = match comp {
                0 => (places[0], 16),
                _ => (places[1], 8),
            };
            let base = pic.planes.base(if comp == 0 { w } else { w / 2 }, n);
            let [y, cb, cr] = S::planes_mut(&mut pic.planes);
            let (plane, width) = match comp {
                0 => (y, w),
                1 => (cb, w / 2),
                _ => (cr, w / 2),
            };
            let x = first % width;
            for row in 0..n {
                let at = first + row * step;
                let y = at / width;
                let held = crate::picture::held(at, base);
                let Some(dst) = plane.get_mut(held..held + n) else {
                    continue;
                };
                let line = from.map(|f| match comp {
                    0 => f.luma(y),
                    c => f.chroma(c - 1, y),
                });
                match line.and_then(|l| l.get(x..x + n)) {
                    Some(src) => dst.copy_from_slice(src),
                    None => dst.fill(S::of(S::GREY)),
                }
            }
        }
    }
    count
}
