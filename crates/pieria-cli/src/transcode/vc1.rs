//! Where `auto` decodes VC-1 for `pieria transcode`: through NVDEC, the one interface a stream
//! of it was seen to decode exactly through, and only its Advanced profile
//! (docs/decisions/gpu-vc1-decode.md). Vulkan Video has no VC-1, and no VA-API driver was seen
//! to decode it exactly, so none comes before NVDEC.

use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::vc1::{Stream, Vc1Step};
use pieria_headers::vc1::{PictureType, Profile};
use pieria_remux::{Elementary, File, each_packet};

use super::video::Input;
use crate::cut::Cut;
use crate::gpu_decode::nvdec::Api;
use crate::{Failure, failure};

/// What `auto` said of a Simple or Main profile stream where NVDEC is, before the processor
/// decoded VC-1: kept for the test that still expects it.
#[cfg(test)]
pub(crate) const ADVANCED_ONLY: &str = "VC-1 is decoded only with --api vaapi or --api nvdec \
     outside its Advanced profile: auto takes that one alone through NVDEC, which wasn't seen to \
     decode the Simple and Main profiles exactly";

/// The interface `auto` decodes a VC-1 stream of `profile` (the probe's number for it)
/// through: NVDEC, on CUDA's first device, for the Advanced profile where `nvdec_present`
/// says NVIDIA's libraries load and no `--device` is given (`device`: under `auto` it numbers
/// Vulkan's devices, which says nothing of CUDA's); the processor for the Simple and Main
/// profiles, which NVDEC wasn't seen to decode exactly, and wherever NVDEC isn't used
/// (docs/decisions/vc1-cpu-decoder.md). `nvdec_present` is asked only when the answer
/// depends on it.
pub(crate) fn auto(
    device: Option<usize>,
    profile: Option<u32>,
    nvdec_present: &dyn Fn() -> bool,
) -> Result<Api, Failure> {
    let advanced = profile == Some(u32::from(Profile::Advanced.number()));
    if advanced && device.is_none() && nvdec_present() {
        return Ok(Api::Nvdec);
    }
    Ok(Api::Cpu)
}

/// The most frames [`delayed`] reads before decoding starts to tell what a track's timestamps
/// are; a track that hasn't said by then is watched as it is decoded ([`Watch`]).
pub(crate) const SCANNED: usize = 120;

/// The frames whose times [`Seen`] keeps: more than an anchor and the B pictures after it.
const KEPT: usize = 64;

/// What a VC-1 track's timestamps were seen to be, from each anchor and the B pictures stored
/// after it: those B pictures are shown before the anchor, so presentation times put theirs
/// before the anchor's and decoding times after it.
#[derive(Default)]
pub(crate) struct Seen {
    /// The last frames' timestamps, the first of them numbered `base`.
    times: std::collections::VecDeque<i64>,
    base: u64,
    /// The first B picture put out since the last anchor was.
    first_b: Option<u64>,
}

impl Seen {
    /// Notes a frame read with timestamp `time`; gives its number.
    pub(crate) fn read(&mut self, time: i64) -> u64 {
        let number = self.base + self.times.len() as u64;
        self.times.push_back(time);
        if self.times.len() > KEPT {
            self.times.pop_front();
            self.base += 1;
        }
        number
    }

    fn time(&self, frame: u64) -> Option<i64> {
        let at = usize::try_from(frame.checked_sub(self.base)?).ok()?;
        self.times.get(at).copied()
    }

    /// Notes that the B or BI picture of frame `frame` was put out.
    pub(crate) fn b_picture(&mut self, frame: u64) {
        self.first_b.get_or_insert(frame);
    }

    /// Notes that the anchor of frame `frame` was put out, after the B pictures stored behind
    /// it. With such B pictures it says what the timestamps are: `Some(true)` for decoding
    /// times, which run a frame ahead of the pictures (the B picture's is not before the
    /// anchor's), `Some(false)` for presentation times (it is before). Other steps back say
    /// nothing, so one stray timestamp doesn't decide; an anchor without B pictures, or one no
    /// longer kept, says nothing either.
    pub(crate) fn anchor(&mut self, frame: u64) -> Option<bool> {
        let b = self.first_b.take().filter(|&b| b > frame)?;
        Some(self.time(b)? >= self.time(frame)?)
    }
}

/// A VC-1 track's frames read beside its decoding, with the decoders' own front end and
/// without a GPU, until they say what its timestamps are.
pub(crate) struct Watch {
    front: Stream,
    steps: Vec<Vc1Step>,
    seen: Seen,
}

impl Watch {
    /// A watch of a stream whose units before its first frame are `config`; none where the
    /// front end refuses them, as the decoder then says why.
    pub(crate) fn new(config: &[Vec<u8>], limits: &Limits) -> Option<Self> {
        let mut front = Stream::new(limits);
        let mut steps = Vec::new();
        for unit in config {
            front.push(unit, &mut steps).ok()?;
        }
        Some(Self {
            front,
            steps,
            seen: Seen::default(),
        })
    }

    /// Takes the next frame's `units` and its timestamp. `Ok(Some(delayed))` once the frames
    /// say what the timestamps are ([`Seen::anchor`]); `Err` where the front end refuses the
    /// frame, which ends the watch.
    pub(crate) fn frame(&mut self, units: &[&[u8]], time: i64) -> Result<Option<bool>, ()> {
        let number = self.seen.read(time);
        self.front.set_tag(Some(number));
        self.steps.clear();
        for unit in units {
            self.front.push(unit, &mut self.steps).map_err(|_| ())?;
        }
        let mut b_decoded = false;
        let mut said = None;
        for step in &self.steps {
            match step {
                Step::Decode(job) => {
                    b_decoded = matches!(job.header.kind, PictureType::B | PictureType::Bi);
                }
                // A B picture is put out as it is decoded, an anchor when the next one comes.
                Step::Output {
                    tag: Some(frame), ..
                } if b_decoded => {
                    self.seen.b_picture(*frame);
                    b_decoded = false;
                }
                Step::Output {
                    tag: Some(frame), ..
                } => said = said.or(self.seen.anchor(*frame)),
                _ => {}
            }
        }
        Ok(said)
    }
}

/// Whether `input`'s Matroska timestamps are decoding times that run a frame ahead of its
/// pictures' times, from its first [`SCANNED`] frames read from where decoding starts; none
/// where they don't say.
/// Matroska stores VC-1 as it stores video from AVI files, and ffmpeg writes such a track's
/// timestamps in decoding order, each anchor's a frame before it is shown where the stream has
/// B pictures, and reads them as decoding times (docs/observations/transcode-nvdec.md); a
/// writer that stores presentation times gives each B picture a time before its anchor's.
/// A stream without B pictures is shown as it is decoded either way. An ASF file's frames come with
/// the times they're shown at (`pieria_asf::ShownOrder`).
pub(crate) fn delayed(input: &Input<'_>, limits: &Limits) -> Result<Option<bool>, Failure> {
    if matches!(input.file, File::Asf(_)) {
        return Ok(Some(false));
    }
    let elementary = Elementary::new(input.file, input.stream).map_err(failure)?;
    let Some(watch) = Watch::new(elementary.config(), limits) else {
        return Ok(None);
    };
    let mut scan = Scan { watch, read: 0 };
    let mut said = None;
    let (source, file) = (input.source, input.file);
    let ended = each_packet(source, file, &input.tracks, input.start, limits, |packet| {
        let units = elementary.units(&packet.data);
        let flow = match units {
            Ok(units) => scan.frame(&units, packet.pts),
            Err(_) => ControlFlow::Break(None),
        };
        Ok(match flow {
            ControlFlow::Break(end) => {
                said = end;
                ControlFlow::Break(())
            }
            ControlFlow::Continue(()) => ControlFlow::Continue(()),
        })
    });
    let ended = Cut::default().ends(source, file, ended, limits);
    ended.map_err(failure)?;
    Ok(said)
}

/// [`delayed`]'s reading of a track's first frames.
pub(crate) struct Scan {
    pub(crate) watch: Watch,
    pub(crate) read: usize,
}

impl Scan {
    /// Takes the next frame: goes on, or ends with what the timestamps are, or with none once
    /// [`SCANNED`] frames are read or the front end refuses one.
    pub(crate) fn frame(&mut self, units: &[&[u8]], time: i64) -> ControlFlow<Option<bool>> {
        self.read += 1;
        match self.watch.frame(units, time) {
            Ok(None) if self.read < SCANNED => ControlFlow::Continue(()),
            Ok(said) => ControlFlow::Break(said),
            Err(()) => ControlFlow::Break(None),
        }
    }
}

/// Has `watch`, if there is one, take a frame read while decoding, its `units` and timestamp:
/// once the frames say what the timestamps are, `presented` is told and the watch ends, as it
/// does where the front end refuses a frame. Decoding times seen so move the pictures from
/// here on a frame on, never back.
pub(crate) fn watched(
    watch: &mut Option<Watch>,
    (units, time): (&[&[u8]], i64),
    presented: &mut crate::gpu_decode::container::Presented,
) {
    let Some(watching) = watch.as_mut() else {
        return;
    };
    match watching.frame(units, time) {
        Ok(None) => {}
        Ok(Some(delayed)) => {
            presented.by_place(delayed);
            *watch = None;
        }
        Err(()) => *watch = None,
    }
}

/// The keyframe reading starts at for a segment that starts at `at`, among keyframes whose
/// timestamps are `stamps`, in order: the last one at or before `at`, or the one before it
/// where `delayed` says that, read from that keyframe, the timestamps are decoding times
/// ([`delayed`]). Such a keyframe is shown after the B pictures stored behind it, which need
/// the anchor before it, and its own time may be past `at`; the keyframe before is shown by
/// the time this one is decoded, so every picture from `at` on is decoded and a run from a
/// later segment makes the segments a run from the start makes. None where reading starts at
/// the file's start.
pub(crate) fn start_keyframe(
    stamps: &[i64],
    at: i64,
    delayed: &dyn Fn(usize) -> Result<Option<bool>, Failure>,
) -> Result<Option<usize>, Failure> {
    let Some(found) = stamps.iter().rposition(|&stamp| stamp <= at) else {
        return Ok(None);
    };
    Ok(match delayed(found)? {
        Some(true) => found.checked_sub(1),
        Some(false) | None => Some(found),
    })
}

#[cfg(test)]
mod tests;
