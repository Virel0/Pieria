//! The decoders: a GPU's, through whichever interface takes the stream, or Pieria's H.264,
//! H.265, AV1, VP9 and MPEG-4 Part 2 decoders on the processor behind the same interface; and Pieria's MPEG-2 decoder
//! on the processor.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::rc::Rc;

use pieria_core::{Limits, Threads};
use pieria_gpu::decode::{Codec as GpuCodec, Frame, Stats};
use pieria_mpeg2::Picture;

use super::tail::{Class, Tail};
use super::{Each, Picker, Plan, Skipping, View, Waiting, Want, dropped, left_out, show, time_of};
use crate::gpu_decode::Api;
use crate::gpu_decode::decoder::Decoder;
use crate::gpu_decode::nvdec::with_decoder;
use crate::gpu_decode::run::{Backend, Stopped};
use crate::stills::reading::{Codec, Coded, Opened};
use crate::{Failure, failure};

/// Where reading starts for `plan`: a window's start, or the file's.
fn from(plan: Plan) -> Option<i64> {
    match plan {
        Plan::Window { from_ns, .. } => Some(from_ns),
        Plan::Keyframes { .. } => None,
    }
}

/// Pictures a decoder left out: skipped, or dropped as unreadable.
fn lost(s: Stats) -> u64 {
    s.skipped_pictures.saturating_add(s.dropped_pictures)
}

/// Frames read before the oldest is fed, their times waiting already, so that when a picture
/// comes out the times of those after it are known: more than a decoder holds back.
const READ_AHEAD: usize = 16;

/// A decoder being fed, and what its pictures go to.
struct Feed<'d, 'g, 'e, 'f> {
    decoder: &'d mut Decoder<'g>,
    waiting: Rc<RefCell<Waiting>>,
    each: &'e mut Each<'f>,
    failed: Option<Failure>,
    shown: &'d mut u64,
    latest: Option<i64>,
    /// Frames read and not yet fed, with their times and classes ([`Tail`]).
    ahead: VecDeque<(Coded, i64, Class)>,
    /// What is wanted of a window's pictures; none for keyframes, which are all fed.
    window: Option<Window>,
    /// For a window of H.264 or VP9 decoded on the processor, the ends of groups of pictures left
    /// out.
    tail: Option<Tail>,
}

impl Feed<'_, '_, '_, '_> {
    /// Hands `unit` to the decoder, or ends the stream without one.
    fn push(&mut self, unit: Option<&[u8]>) -> Result<(), Stopped> {
        let (waiting, each, failed, shown) = (
            &*self.waiting,
            &mut *self.each,
            &mut self.failed,
            &mut *self.shown,
        );
        let mut sink = |frame: &Frame<'_>| {
            *shown += 1;
            show(waiting, each, failed, View::Gpu(frame))
        };
        let pushed = match unit {
            Some(unit) => self.decoder.push(unit, &mut sink),
            None => self.decoder.finish(&mut sink),
        };
        match self.failed.take() {
            Some(f) => Err(f.into()),
            None => pushed,
        }
    }

    /// Reads one frame: its time waits for its picture, and the oldest frame read is fed once
    /// enough are ahead of it (all of them at the end, without `f`).
    fn read(
        &mut self,
        opened: &Opened,
        f: Option<Coded>,
        first_key: Option<i64>,
    ) -> Result<(), Stopped> {
        let keep = match f {
            Some(f) => {
                let t = time_of(&f, &mut self.latest, opened.frame_ns);
                self.waiting.borrow_mut().add(t);
                let class = match &mut self.tail {
                    Some(tail) => tail.classify(&units(opened, &f.data)),
                    None => Class::Other,
                };
                self.ahead.push_back((f, t, class));
                READ_AHEAD
            }
            None => 0,
        };
        while self.ahead.len() > keep {
            if let Some((f, t, class)) = self.ahead.pop_front() {
                let disposable = unwanted(
                    self.window.as_ref(),
                    &self.waiting,
                    opened,
                    (&f, t),
                    first_key,
                );
                // Every frame goes by the tail's rule, so it sees each in turn.
                let tail = self.in_tail((t, class), keep == 0, first_key);
                if tail && !disposable {
                    dropped(&mut self.waiting.borrow_mut(), first_key, t);
                }
                if disposable || tail {
                    continue;
                }
                self.feed(opened, &f, t, first_key)?;
            }
        }
        Ok(())
    }

    /// Whether the frame shown at `t`, of class `class`, is left out as the end of its group
    /// of pictures ([`Tail::leaves_out`]), the frames still ahead being the last if `end`.
    fn in_tail(&mut self, (t, class): (i64, Class), end: bool, first_key: Option<i64>) -> bool {
        let (Some(tail), Some(window)) = (&mut self.tail, &self.window) else {
            return false;
        };
        let waiting = self.waiting.borrow();
        let ahead = self.ahead.iter().map(|&(_, t, class)| (t, class));
        let measured = |t| (window.want)(t, &waiting);
        tail.leaves_out((t, class), ahead, (end, first_key), measured)
    }

    /// Feeds one frame's units; a picture the decoder leaves out takes a time with it.
    fn feed(
        &mut self,
        opened: &Opened,
        f: &Coded,
        t: i64,
        first_key: Option<i64>,
    ) -> Result<(), Stopped> {
        let before = lost(self.decoder.stats());
        match &opened.elementary {
            Some(e) => {
                for unit in e.units(&f.data).map_err(failure)? {
                    self.push(Some(unit))?;
                }
            }
            None => {
                for unit in annex_b(&f.data) {
                    self.push(Some(unit))?;
                }
            }
        }
        for _ in before..lost(self.decoder.stats()) {
            left_out(&mut self.waiting.borrow_mut(), first_key, t);
        }
        Ok(())
    }
}

/// A frame's units for telling what it is: none where they don't split.
fn units<'a>(opened: &Opened, data: &'a [u8]) -> Vec<&'a [u8]> {
    match &opened.elementary {
        Some(e) => e.units(data).unwrap_or_default(),
        None => annex_b(data),
    }
}

/// Whether frame `f`, shown at `t`, is left out of decoding, a time with it: in a window, a
/// frame no other is decoded from whose picture isn't wanted. The time goes as [`dropped`]
/// says, `first_key` being the time of the first keyframe fed.
fn unwanted(
    window: Option<&Window>,
    waiting: &RefCell<Waiting>,
    opened: &Opened,
    (f, t): (&Coded, i64),
    first_key: Option<i64>,
) -> bool {
    let Some(window) = window else {
        return false;
    };
    // Every frame goes by the skipping rule, wanted or not, so it sees each in turn.
    let may = window.skipping.may_leave_out(opened, &f.data);
    let drop = may && !(window.want)(t, &waiting.borrow());
    if drop {
        dropped(&mut waiting.borrow_mut(), first_key, t);
    }
    drop
}

/// What a window wants of its pictures, and which of its frames may still be left out.
struct Window {
    want: Want,
    skipping: Skipping,
}

/// A window's wants, which may leave frames out; none for keyframes.
fn window(plan: Plan, want: &Want, limits: &Limits) -> Option<Window> {
    matches!(plan, Plan::Window { .. }).then(|| Window {
        want: Rc::clone(want),
        skipping: Skipping::new(limits),
    })
}

/// The most threads H.264 is decoded on where the host gives no count: each holds pictures, and
/// past these the memory grows more than the time shrinks (`docs/decisions/threads.md`).
/// Keyframes alone come one at a time, seconds apart.
const MOST_KEYFRAMES: usize = 4;
const MOST_WINDOW: usize = 12;

/// The threads to decode what `plan` picks on where the host gives no count, if not the
/// decoder's own default.
fn fewer(codec: GpuCodec, plan: Plan) -> Option<Threads> {
    let most = match (codec, plan) {
        (GpuCodec::H264, Plan::Window { .. }) => MOST_WINDOW,
        (GpuCodec::H264, _) => MOST_KEYFRAMES,
        _ => return None,
    };
    Some(Threads::new(pieria_h264::default_threads().get().min(most)))
}

/// Decodes on a GPU through `api`, or H.264, H.265, AV1 and VP9 on the processor on `threads` (if
/// none, as [`fewer`] says, or their decoders' default) where [`with_decoder`] says so, counting the
/// pictures shown in `shown`.
pub(super) fn gpu(
    opened: &Opened,
    plan: Plan,
    (api, codec, threads): (Api, GpuCodec, Option<Threads>),
    limits: &Limits,
    (want, each): (&Want, &mut Each<'_>),
    shown: &mut u64,
) -> Result<&'static str, Stopped> {
    let threads = threads.or_else(|| fewer(codec, plan));
    with_decoder((api, codec, None), (threads, limits), |decoder| {
        feed_all(opened, plan, decoder, limits, (want, each), shown)
    })
}

/// Feeds what `plan` picks of `opened` to `decoder`, as [`gpu`] says.
fn feed_all(
    opened: &Opened,
    plan: Plan,
    decoder: &mut Decoder<'_>,
    limits: &Limits,
    (want, each): (&Want, &mut Each<'_>),
    shown: &mut u64,
) -> Result<&'static str, Stopped> {
    let waiting = Rc::new(RefCell::new(Waiting::default()));
    let (asked, wanted) = (Rc::clone(&waiting), Rc::clone(want));
    decoder.set_wanted(move || {
        let w = asked.borrow();
        w.next().is_none_or(|t| wanted(t, &w))
    });
    if opened.luma_only {
        decoder.set_luma_only();
    }
    // The decoders on GPUs keep their own buffers, so the ends of groups of pictures are left
    // out only for the processor's, whose buffer this follows.
    let ends = decoder.api() == "cpu" && matches!(plan, Plan::Window { .. });
    let tail = match opened.codec {
        Codec::H264 if ends => {
            let config = opened.elementary.as_ref().map_or(&[][..], |e| e.config());
            Some(Tail::new(limits, config))
        }
        Codec::Vp9 if ends => Some(Tail::vp9()),
        _ => None,
    };
    let mut feed = Feed {
        decoder,
        waiting,
        each,
        failed: None,
        shown,
        latest: None,
        ahead: VecDeque::new(),
        window: window(plan, want, limits),
        tail,
    };
    if let Some(e) = &opened.elementary {
        for unit in e.config() {
            feed.push(Some(unit))?;
        }
    }
    let mut picker = Picker::new(plan);
    let mut stopped = None;
    opened.each_frame(from(plan), limits, &mut |coded| {
        for f in picker.take(coded, limits)? {
            if let Err(s) = feed.read(opened, Some(f), picker.first_key) {
                stopped = Some(s);
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(if picker.stop {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    if let Some(s) = stopped {
        return Err(s);
    }
    feed.read(opened, None, picker.first_key)?;
    feed.push(None)?;
    Ok(feed.decoder.api())
}

/// The NAL units of an Annex B byte stream held whole: each from after a start code to the
/// next, less the zero bytes before that one.
pub(crate) fn annex_b(data: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = data
        .windows(3)
        .enumerate()
        .filter(|(_, w)| *w == [0, 0, 1])
        .map(|(at, _)| at + 3)
        .collect();
    starts
        .iter()
        .enumerate()
        .filter_map(|(k, &start)| {
            let end = starts.get(k + 1).map_or(data.len(), |&next| next - 3);
            let unit = data.get(start..end.max(start))?;
            let zeros = unit.iter().rev().take_while(|&&b| b == 0).count();
            unit.get(..unit.len() - zeros).filter(|u| !u.is_empty())
        })
        .collect()
}

/// Decodes MPEG-2 on the processor with `threads`, reading ahead as the GPU's decoders do.
pub(super) fn mpeg2(
    opened: &Opened,
    plan: Plan,
    threads: Threads,
    limits: &Limits,
    (want, each): (&Want, &mut Each<'_>),
) -> Result<(), Failure> {
    let waiting = RefCell::new(Waiting::default());
    let failed: RefCell<Option<Failure>> = RefCell::new(None);
    let window = window(plan, want, limits);
    let ran = pieria_mpeg2::decode_threaded(threads, *limits, |d| {
        let mut out = |p: &Picture<'_>| {
            let mut stop = failed.borrow_mut();
            if stop.is_none() {
                let _ = show(&waiting, each, &mut stop, View::Mpeg2(p));
            }
        };
        let header = opened.mpeg2_header();
        if !header.is_empty() {
            d.push(&header, &mut out).map_err(failure)?;
        }
        let (mut picker, mut latest) = (Picker::new(plan), None);
        let mut ahead: VecDeque<(Coded, i64)> = VecDeque::new();
        // Feeds the frames read past those kept ahead (all of them at the end).
        let feed = |ahead: &mut VecDeque<(Coded, i64)>,
                    keep,
                    first_key,
                    d: &mut pieria_mpeg2::Decoder,
                    out: &mut dyn FnMut(&Picture<'_>)| {
            while ahead.len() > keep {
                let Some((f, t)) = ahead.pop_front() else {
                    break;
                };
                if unwanted(window.as_ref(), &waiting, opened, (&f, t), first_key) {
                    continue;
                }
                let before = d.stats();
                d.push(&f.data, out)?;
                let lost = |s: pieria_mpeg2::Stats| s.skipped.saturating_add(s.broken_link);
                for _ in lost(before)..lost(d.stats()) {
                    left_out(&mut waiting.borrow_mut(), first_key, t);
                }
            }
            Ok::<(), pieria_core::Error>(())
        };
        opened.each_frame(from(plan), limits, &mut |coded| {
            for f in picker.take(coded, limits)? {
                let t = time_of(&f, &mut latest, opened.frame_ns);
                waiting.borrow_mut().add(t);
                ahead.push_back((f, t));
            }
            feed(&mut ahead, READ_AHEAD, picker.first_key, d, &mut out)?;
            let done = picker.stop || failed.borrow().is_some();
            Ok(if done {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            })
        })?;
        feed(&mut ahead, 0, picker.first_key, d, &mut out).map_err(failure)?;
        d.finish(&mut out).map_err(failure)
    });
    ran.map_err(failure)??;
    match failed.into_inner() {
        Some(f) => Err(f),
        None => Ok(()),
    }
}
