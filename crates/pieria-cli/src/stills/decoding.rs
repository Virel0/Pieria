//! Decoding the frames a plan picks — keyframes only, or every frame of a window — on a GPU
//! (H.264, H.265, AV1, VP9) or on the processor (MPEG-2, MPEG-4 Part 2, VP8, H.264, H.265 and AV1 with `--api cpu`
//! or where the machine has no GPU interface, and VP9 where no GPU decodes it), handing on each picture with its time.
//!
//! Decoders put pictures out in presentation order without their times, so the times come from
//! the frames fed: each picture takes the earliest time of the frames fed and not yet shown. A
//! frame the decoder leaves out (H.265's RASL pictures and MPEG-2's open-GOP B-pictures where
//! decoding starts, AV1's, VP8's and VP9's frames before a key frame, pictures dropped as unreadable) takes its
//! time out with it: one shown before the first keyframe fed, as those are, or else its own.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io;
use std::rc::Rc;

use pieria_core::{Limits, Threads};
use pieria_gpu::decode::Codec as GpuCodec;
use pieria_headers::mpeg4;

use super::picture::View;
use super::reading::{Codec, Coded, HEVC_SPS, Opened, hevc_type, sub_layers};
use crate::Failure;
use crate::gpu_decode::Api;
use crate::gpu_decode::cpu::{deep, free_threads};

mod av1;
mod engines;
mod tail;
mod vc1;

use av1::Av1;
use engines::{gpu, mpeg2};
use vc1::Vc1;

/// How far past a window's end frames are still read, for pictures shown before its end that
/// are decoded later.
const PAST_END_NS: i64 = 1_000_000_000;

/// Which frames are decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plan {
    /// Keyframes only, each decoded alone: for MPEG-2, MPEG-4 Part 2, AV1 and VP9, the first and each shown at
    /// least `every_ns` after the last one decoded, as those need no others to decode and come
    /// out in the order they go in; for H.264 and H.265 every keyframe, as their order counts
    /// are only sure to come out in order across the gaps an encoder leaves between keyframes.
    /// Keyframes shown before `from_ns`, which an edit list leaves out, start no interval.
    Keyframes { every_ns: i64, from_ns: i64 },
    /// Every frame shown from `from_ns` to `until_ns`, from the last keyframe at or before
    /// `from_ns`.
    Window { from_ns: i64, until_ns: i64 },
}

impl Plan {
    /// The plan as a stream of `codec` is decoded by it: every keyframe for H.264 and H.265
    /// ([`Plan::Keyframes`] says why).
    pub(crate) fn for_codec(self, codec: Codec) -> Self {
        match (self, codec) {
            (Self::Keyframes { from_ns, .. }, Codec::H264 | Codec::H265) => Self::Keyframes {
                every_ns: 0,
                from_ns,
            },
            _ => self,
        }
    }
}

/// The times of the frames fed and not yet shown, earliest first.
#[derive(Debug, Default)]
pub(crate) struct Waiting {
    times: BTreeMap<i64, u32>,
}

impl Waiting {
    fn add(&mut self, t: i64) {
        *self.times.entry(t).or_default() += 1;
    }

    fn remove(&mut self, t: i64) {
        if let Some(n) = self.times.get_mut(&t) {
            *n -= 1;
            if *n == 0 {
                self.times.remove(&t);
            }
        }
    }

    /// The time of the next picture to come out.
    fn next(&self) -> Option<i64> {
        self.times.keys().next().copied()
    }

    fn earliest(&mut self) -> Option<i64> {
        let t = *self.times.keys().next()?;
        self.remove(t);
        Some(t)
    }

    /// Whether a frame waiting is shown after `low` and before `high`.
    pub(crate) fn any_between(&self, low: i64, high: i64) -> bool {
        low < high
            && self
                .times
                .range(low.saturating_add(1)..high)
                .next()
                .is_some()
    }
}

/// A picture with its time, and the times of the frames still to come out.
pub(crate) struct Shown<'a> {
    pub(crate) pts_ns: i64,
    pub(crate) view: View<'a>,
    pub(crate) waiting: &'a Waiting,
}

/// What takes each picture.
pub(crate) type Each<'a> = dyn FnMut(Shown<'_>) -> Result<(), Failure> + 'a;

/// Whether the picture shown at a time, with the times still to come out beside it, is wanted:
/// a GPU that can leaves the others' samples where they are. The taker asks the same.
pub(crate) type Want = Rc<dyn Fn(i64, &Waiting) -> bool>;

/// Which frames of the file go to the decoder, as a plan says.
struct Picker {
    plan: Plan,
    /// In a window, the frames from the last keyframe at or before its start, until a frame
    /// shown from its start on comes.
    held: Vec<Coded>,
    held_bytes: u64,
    started: bool,
    stop: bool,
    /// The time of the first keyframe fed.
    first_key: Option<i64>,
    /// The time of the last keyframe fed.
    last_key: Option<i64>,
}

impl Picker {
    fn new(plan: Plan) -> Self {
        Self {
            plan,
            held: Vec::new(),
            held_bytes: 0,
            started: false,
            stop: false,
            first_key: None,
            last_key: None,
        }
    }

    /// The frames to feed now that `f` has been read.
    fn take(&mut self, f: Coded, limits: &Limits) -> Result<Vec<Coded>, pieria_core::Error> {
        let (from_ns, until_ns) = match self.plan {
            Plan::Window { from_ns, until_ns } => (from_ns, until_ns),
            Plan::Keyframes { every_ns, from_ns } => {
                let due = match (self.last_key, f.pts_ns) {
                    (_, Some(t)) if t < from_ns => false,
                    (Some(last), Some(t)) => t.saturating_sub(last) >= every_ns,
                    _ => true,
                };
                if !(f.keyframe && due) {
                    return Ok(Vec::new());
                }
                self.first_key = self.first_key.or(f.pts_ns);
                self.last_key = f.pts_ns.or(self.last_key);
                return Ok(vec![f]);
            }
        };
        if self.started {
            if f.pts_ns
                .is_some_and(|t| t >= until_ns.saturating_add(PAST_END_NS))
            {
                self.stop = true;
                return Ok(Vec::new());
            }
            return Ok(vec![f]);
        }
        if f.keyframe && f.pts_ns.is_none_or(|t| t <= from_ns) {
            self.first_key = f.pts_ns;
            self.held.clear();
            self.held_bytes = 0;
        } else if self.held.is_empty() && !f.keyframe {
            // Before any keyframe: nothing can be decoded from it.
            return Ok(Vec::new());
        } else if f.keyframe || f.pts_ns.is_some_and(|t| t >= from_ns) {
            if self.held.is_empty() {
                self.first_key = f.pts_ns;
            }
            self.started = true;
            let mut out = std::mem::take(&mut self.held);
            out.push(f);
            return Ok(out);
        }
        self.held_bytes = self.held_bytes.saturating_add(f.data.len() as u64);
        limits.allocation(self.held_bytes, 0)?;
        self.held.push(f);
        Ok(Vec::new())
    }
}

/// The most threads H.264 decodes a `plan` on where the caller gives no count: more took memory, up to
/// more than ffmpeg's, for little time (`docs/benchmarks/2026-12-28-stills-threads.md`).
const fn most_h264(plan: Plan) -> usize {
    match plan {
        Plan::Keyframes { .. } => 3,
        Plan::Window { .. } => 11,
    }
}

/// The most threads VP9 is decoded on for stills where the host gives no count: with more, the
/// frames held take more memory than ffmpeg's search does
/// (`docs/benchmarks/2026-12-29-vp9-cpu-threads.md`).
const MOST_VP9: usize = 8;

/// The threads to decode what `plan` picks on where the host gives no count, if fewer than the
/// decoder's own default.
fn fewer(codec: GpuCodec, plan: Plan) -> Option<Threads> {
    let (threads, most) = match codec {
        GpuCodec::H264 => (pieria_h264::default_threads(), most_h264(plan)),
        GpuCodec::Vp9 => (pieria_vp9::default_threads(), MOST_VP9),
        _ => return None,
    };
    Some(Threads::new(threads.get().min(most)))
}

/// Decodes what `plan` picks of `opened`'s video, handing each picture to `each`, through a
/// GPU (`api` choosing the interface) or on the processor with `threads`: MPEG-2, MPEG-4 Part 2 and VP8 always, H.264,
/// H.265 and AV1 as `api` and the machine say ([`crate::gpu_decode::cpu::chosen`]), and wherever
/// `api` leaves the choice to Pieria H.264 of more than 8 bits ([`deep`]) and VP9 no GPU decodes
/// ([`crate::gpu_decode::vp9_choice::here`]). Without
/// `threads`, MPEG-2 and MPEG-4 Part 2 take the processors free and the others what their decoders take by default
/// (`pieria_h264::default_threads`, `pieria_hevc::default_threads`,
/// `pieria_av1dec::default_threads`, `pieria_vp8::default_threads`,
/// `pieria_vp9::default_threads`), H.264 at most [`most_h264`] and VP9 [`MOST_VP9`].
/// Gives the decoder used: `vulkan`, `vaapi`, `nvdec` or `cpu`.
/// Pictures `want` passes over may come to `each` or not.
pub(crate) fn decode(
    opened: &Opened,
    plan: Plan,
    (api, threads): (Api, Option<Threads>),
    limits: &Limits,
    want: &Want,
    each: &mut Each<'_>,
) -> Result<&'static str, Failure> {
    let plan = plan.for_codec(opened.codec);
    let codec = match opened.codec {
        Codec::Mpeg2 => {
            let threads = threads.unwrap_or_else(free_threads);
            return mpeg2(opened, plan, threads, limits, (want, each)).map(|()| "cpu");
        }
        Codec::H264 => GpuCodec::H264,
        Codec::H265 => GpuCodec::H265,
        Codec::Av1 => GpuCodec::Av1,
        Codec::Vp8 => GpuCodec::Vp8,
        Codec::Vp9 => GpuCodec::Vp9,
        Codec::Mpeg4 => GpuCodec::Mpeg4,
        Codec::Vc1 => GpuCodec::Vc1,
    };
    let threads = threads.or_else(|| fewer(codec, plan));
    let api = deep::settled(api, codec, None, opened.deep);
    let mut shown = 0;
    match gpu(
        opened,
        plan,
        (api, codec, threads),
        limits,
        (want, each),
        &mut shown,
    ) {
        Err(stopped) if api == Api::Auto && shown == 0 && stopped.nvdec_takes_over(0) => gpu(
            opened,
            plan,
            (Api::Nvdec, codec, threads),
            limits,
            (want, each),
            &mut shown,
        ),
        other => other,
    }
    .map_err(|s| s.failure)
}

/// Whether a frame's pictures are ones no other picture is decoded from, so that leaving it
/// out changes nothing else: H.264 slices with `nal_ref_idc` 0 (ITU-T H.264, 7.4.1); H.265
/// sub-layer non-reference pictures (`TRAIL_N`, `TSA_N`, `STSA_N`, `RADL_N` and `RASL_N`) of
/// the highest sub-layer, where a Matroska or MP4 configuration says which that is (ITU-T
/// H.265, 7.4.2.2); MPEG-2 B-pictures (ITU-T H.262, 6.3.9), and MPEG-4 Part 2's. AV1's are told by the
/// stream so far ([`Skipping`]), and VC-1's; VP8's and VP9's frames all may leave something to the next one.
pub(crate) fn disposable(opened: &Opened, data: &[u8]) -> bool {
    let units = || match &opened.elementary {
        Some(e) => e.units(data).unwrap_or_default(),
        None => engines::annex_b(data),
    };
    match opened.codec {
        Codec::H264 => {
            let slices: Vec<u8> = units()
                .iter()
                .filter_map(|u| u.first().copied())
                .filter(|h| matches!(h & 0x1F, 1 | 5))
                .collect();
            !slices.is_empty() && slices.iter().all(|h| h & 0x60 == 0)
        }
        Codec::Mpeg2 => {
            let types: Vec<u8> = data
                .windows(6)
                .filter(|w| w.starts_with(&[0, 0, 1, 0]))
                .filter_map(|w| w.get(5).map(|b| (b >> 3) & 7))
                .collect();
            !types.is_empty() && types.iter().all(|&t| t == 3)
        }
        Codec::Mpeg4 => {
            let mut kinds = mpeg4::pictures(data).map(|p| p.1).peekable();
            kinds.peek().is_some() && kinds.all(|k| k == mpeg4::PictureType::B)
        }
        Codec::H265 => {
            let Some(top) = opened.hevc_top_layer else {
                return false;
            };
            let pictures: Vec<(u8, Option<u8>)> = units()
                .iter()
                .filter_map(|u| Some(((u.first()? >> 1) & 0x3F, (u.get(1)? & 7).checked_sub(1))))
                .filter(|&(kind, _)| kind < 32)
                .collect();
            !pictures.is_empty()
                && pictures
                    .iter()
                    .all(|&(kind, layer)| matches!(kind, 0 | 2 | 4 | 6 | 8) && layer == Some(top))
        }
        Codec::Av1 | Codec::Vp8 | Codec::Vp9 | Codec::Vc1 => false,
    }
}

/// Whether frames may still be left out as [`disposable`] says, as a window's frames go by in
/// decoding order. An H.265 stream whose configuration names a highest sub-layer can later
/// start a coded video sequence with more (a sequence parameter set sent in band), where a
/// picture of the old highest sub-layer may be referred to by one above it: from the first
/// frame that shows that, a sequence parameter set allowing more sub-layers, one that doesn't
/// read, or a picture above the configuration's highest, nothing more is left out. AV1's frame
/// headers read only with those before them, so every one is followed here ([`Av1`]), as are
/// VC-1's sequence and entry point headers ([`Vc1`]).
pub(crate) struct Skipping {
    limits: Limits,
    stopped: Cell<bool>,
    av1: RefCell<Option<Av1>>,
    vc1: RefCell<Option<Vc1>>,
    /// The latest time of a VC-1 frame that may not be left out.
    latest: Cell<Option<i64>>,
}

impl Skipping {
    /// A stream's start, where frames may be left out, sequence parameter sets read within
    /// `limits`.
    pub(crate) fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            stopped: Cell::new(false),
            av1: RefCell::new(None),
            vc1: RefCell::new(None),
            latest: Cell::new(None),
        }
    }

    /// Takes in frame `data`, the next in decoding order, and says whether it may be left out:
    /// whether it's [`disposable`] and nothing yet has stopped leaving frames out. Every frame
    /// must be shown to it, those not to be left out too.
    pub(crate) fn may_leave_out(&self, opened: &Opened, data: &[u8]) -> bool {
        if !self.stopped.get() && raises_layers(opened, data, &self.limits) {
            self.stopped.set(true);
        }
        if opened.codec == Codec::Av1 && !self.stopped.get() {
            let mut av1 = self.av1.borrow_mut();
            let av1 = av1.get_or_insert_with(|| Av1::new(opened, &self.limits));
            let read = av1.unreferenced(data, &self.limits);
            self.stopped.set(read.is_none());
            return read.unwrap_or(false);
        }
        if opened.codec == Codec::Vc1 {
            let mut vc1 = self.vc1.borrow_mut();
            let vc1 = vc1.get_or_insert_with(|| Vc1::new(opened));
            return vc1.unreferenced(opened, data, &self.limits);
        }
        !self.stopped.get() && disposable(opened, data)
    }

    /// Whether frame `data`, the next in decoding order, may be left out as
    /// [`may_leave_out`](Self::may_leave_out) says, its time `t` with it. Some files give VC-1's
    /// frames their times in decoding order (Matroska's `V_MS/VFW/FOURCC` tracks from some
    /// writers): a B picture, shown before the anchor decoded before it, then has a later time than
    /// that one's, which another picture takes when it is shown, and stays.
    pub(crate) fn may_leave_out_at(&self, opened: &Opened, data: &[u8], t: i64) -> bool {
        let may = self.may_leave_out(opened, data);
        if opened.codec != Codec::Vc1 {
            return may;
        }
        let latest = self.latest.get();
        if !may {
            self.latest.set(latest.max(Some(t)));
        }
        may && latest.is_some_and(|latest| t < latest)
    }
}

/// Whether H.265 frame `data` shows more temporal sub-layers than `opened`'s configuration
/// allows: a sequence parameter set allowing more, or one that doesn't read, or a picture of a
/// sub-layer above the highest.
fn raises_layers(opened: &Opened, data: &[u8], limits: &Limits) -> bool {
    let (Codec::H265, Some(top), Some(e)) =
        (opened.codec, opened.hevc_top_layer, &opened.elementary)
    else {
        return false;
    };
    e.units(data)
        .unwrap_or_default()
        .iter()
        .any(|u| match hevc_type(u) {
            Some(HEVC_SPS) => sub_layers(u, limits).is_none_or(|n| n > top),
            Some(kind) if kind < 32 => u
                .get(1)
                .and_then(|h| (h & 7).checked_sub(1))
                .is_none_or(|layer| layer > top),
            _ => false,
        })
}

/// The frame time to keep for a frame fed without one: a frame after the latest so far.
fn time_of(f: &Coded, latest: &mut Option<i64>, frame_ns: i64) -> i64 {
    let t = f
        .pts_ns
        .unwrap_or_else(|| latest.map_or(0, |l| l.saturating_add(frame_ns)));
    *latest = Some(latest.map_or(t, |l| l.max(t)));
    t
}

/// Takes the time of a frame the decoder left out out of `waiting`: the earliest before
/// `first_key`, or `own`.
fn left_out(waiting: &mut Waiting, first_key: Option<i64>, own: i64) {
    let leading = waiting
        .times
        .keys()
        .next()
        .copied()
        .filter(|&t| first_key.is_some_and(|k| t < k));
    waiting.remove(leading.unwrap_or(own));
}

/// Takes the time of a frame left out before it's fed out of `waiting`: for a leading picture
/// (shown before `first_key`), as [`left_out`] takes a time for one the decoder leaves out, the
/// earliest waiting, so that the two never take the same time twice and leave another; for any
/// other, `own`.
fn dropped(waiting: &mut Waiting, first_key: Option<i64>, own: i64) {
    if first_key.is_some_and(|k| own < k) {
        left_out(waiting, first_key, own);
    } else {
        waiting.remove(own);
    }
}

/// Hands a picture to `each` with the earliest time waiting; a picture with no frame fed for
/// it (none waiting), or brought without its samples, is passed over.
fn show(
    waiting: &RefCell<Waiting>,
    each: &mut Each<'_>,
    failed: &mut Option<Failure>,
    view: View<'_>,
) -> io::Result<()> {
    let Some(pts_ns) = waiting.borrow_mut().earliest() else {
        return Ok(());
    };
    if matches!(view, View::Gpu(f) if f.data.is_empty()) {
        return Ok(());
    }
    let w = waiting.borrow();
    each(Shown {
        pts_ns,
        view,
        waiting: &w,
    })
    .map_err(|f| {
        *failed = Some(f);
        io::Error::other("stopped")
    })
}

#[cfg(test)]
mod tests;
