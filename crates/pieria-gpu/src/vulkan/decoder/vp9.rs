//! VP9's part of a decoder: its own structures for a decode (`StdVideoDecodeVP9PictureInfo` and
//! its Vulkan wrapper, with where the frame's compressed header and tiles start), kept with the
//! decode's [`Scope`] until the GPU is done with them. VP9 has no session parameters and no
//! structure of its own for a DPB slot.
//!
//! Each frame's bitstream is its bytes alone, out of any superframe, so its uncompressed header
//! is at offset 0, its compressed header straight after, and its tiles after that.
//! `UsePrevFrameMvs` (7.2.6 of the VP9 specification) depends on the frame decoded before, so
//! [`Front`] works it out as the front end's jobs go by.

pub(super) mod ffi;
mod header;

use std::ptr;

use ash::vk;
use pieria_core::Limits;
use pieria_headers::vp9::FrameHeader;

use self::header::{StdPicture, std_picture};
use super::coding::{self, Scope, ScopeParts};
use super::{FrontEnd, Picture, Session};
use crate::decode::vp9::{self as front, Job, Vp9Step};
use crate::decode::{DecodeError, Format, Stats, Step};

/// `StdVideoVP9Level` for a VP9 stream, which codes no level: the lowest, 1.0, as AV1's
/// streams of no level pass; the device's sizes and slots, checked besides, say whether it
/// decodes the stream.
pub(super) const STD_LEVEL: u32 = 0;

/// A VP9 frame to decode, and whether it uses the motion vectors of the frame decoded before.
pub(crate) struct Vp9Job {
    job: Job,
    use_prev_frame_mvs: bool,
}

/// The VP9 front end, with what the frame decoded last leaves for the next: its size and
/// whether it was shown; and whether a frame was shown again (`show_existing_frame`) since.
pub(crate) struct Front {
    stream: front::Stream,
    last: Option<([u32; 2], bool)>,
    /// Whether a frame shown as decoded waits for its output step.
    showing: bool,
    /// Whether a frame was shown again since the last frame decoded.
    shown_again: bool,
}

/// `UsePrevFrameMvs` for the frame `h` describes, after a frame of `last`'s size and
/// `show_frame` (none for the first): set where the size is the same, the last frame was
/// shown, and this frame is neither error resilient nor intra (7.2.6).
pub(super) fn uses_prev_frame_mvs(last: Option<([u32; 2], bool)>, h: &FrameHeader) -> bool {
    last.is_some_and(|(size, shown)| size == h.size && shown)
        && !h.error_resilient_mode
        && !h.intra()
}

/// Refuses a frame Pieria can't describe to Vulkan Video with certainty:
///
/// - an intra-only or error resilient frame with `reset_frame_context` 2 and a coded
///   `frame_context_idx` other than 0: the context reset is the coded one, but the frame
///   decodes with context 0, and the structure has one index for both;
/// - after a frame shown again (`show_existing_frame`, `shown_again`), an inter frame, not
///   error resilient, of the last decoded frame's size: 7.2.6 leaves the frame shown again out
///   of `UsePrevFrameMvs`, but whether decoders do isn't known here, so neither reading is
///   given to a driver.
pub(super) fn refuse(
    h: &FrameHeader,
    last: Option<([u32; 2], bool)>,
    shown_again: bool,
) -> Result<(), DecodeError> {
    if (h.intra_only || h.error_resilient_mode)
        && h.reset_frame_context == 2
        && h.coded_frame_context_idx != 0
    {
        return Err(DecodeError::Unsupported(
            "a VP9 frame resetting a frame context other than the one it decodes with isn't \
             decoded through Vulkan Video"
                .to_owned(),
        ));
    }
    let same_size = last.is_some_and(|(size, _)| size == h.size);
    if shown_again && same_size && !h.error_resilient_mode && !h.intra() {
        return Err(DecodeError::Unsupported(
            "a VP9 inter frame after show_existing_frame isn't decoded through Vulkan Video"
                .to_owned(),
        ));
    }
    Ok(())
}

impl Front {
    /// The step `step` is, its job marked with `UsePrevFrameMvs`, or why it is refused.
    fn step(&mut self, step: Vp9Step) -> Result<Step<Vp9Job>, DecodeError> {
        Ok(match step {
            Step::Decode(job) => {
                let h = &job.header;
                refuse(h, self.last, self.shown_again)?;
                let use_prev_frame_mvs = uses_prev_frame_mvs(self.last, h);
                self.last = Some((h.size, h.show_frame));
                self.showing = h.show_frame;
                self.shown_again = false;
                Step::Decode(Box::new(Vp9Job {
                    job: *job,
                    use_prev_frame_mvs,
                }))
            }
            Step::Conceal { from, to } => Step::Conceal { from, to },
            Step::Output { slot, order, tag } => {
                // A frame shown as decoded is put out straight after it; any other output
                // shows a frame again.
                if !std::mem::take(&mut self.showing) {
                    self.shown_again = true;
                }
                Step::Output { slot, order, tag }
            }
        })
    }
}

impl FrontEnd for Front {
    type Job = Vp9Job;
    fn new(limits: &Limits) -> Self {
        Self {
            stream: front::Stream::new(limits),
            last: None,
            showing: false,
            shown_again: false,
        }
    }
    /// Takes a chunk, a frame or a superframe, as a container stores it.
    fn push(&mut self, unit: &[u8], steps: &mut Vec<Step<Vp9Job>>) -> Result<(), DecodeError> {
        let mut own = Vec::new();
        // The steps given before a refusal are taken all the same, as for the other codecs.
        let result = self.stream.push(unit, &mut own);
        for step in own {
            steps.push(self.step(step)?);
        }
        result
    }
    /// Nothing waits at the end: each frame shown is read out as it comes.
    fn finish(&mut self, _steps: &mut Vec<Step<Vp9Job>>) {}
    fn stats(&self) -> Stats {
        self.stream.stats()
    }
    fn set_tag(&mut self, tag: Option<u64>) {
        self.stream.set_tag(tag);
    }
}

/// Every structure one VP9 decode names: its codec's, and its [`Scope`].
pub(crate) struct Recorded {
    picture: Box<StdPicture>,
    picture_info: ffi::PictureInfo,
    scope: Option<Scope>,
}

impl Recorded {
    /// The decode's scope.
    pub(super) fn scope(&self) -> Option<&Scope> {
        self.scope.as_ref()
    }
}

/// Where the frame's compressed header and its tiles start in its bytes, which must hold some
/// tile bytes after its headers and be no longer than Vulkan's 32-bit offsets reach.
pub(super) fn offsets(job: &Job) -> Result<[u32; 2], DecodeError> {
    let h = &job.header;
    let tiles = h
        .uncompressed_size
        .checked_add(u32::from(h.compressed_size));
    match (tiles, u32::try_from(job.bitstream.len())) {
        (Some(tiles), Ok(length)) if h.uncompressed_size > 0 && tiles < length => {
            Ok([h.uncompressed_size, tiles])
        }
        _ => Err(DecodeError::Internal("a VP9 frame's tiles past its bytes")),
    }
}

/// Where the frame's compressed header and tiles start, and the slot of each of `LAST_FRAME`
/// to `ALTREF_FRAME` (-1 for none), as a decode of `job` names them, its standard structures
/// built besides: what [`crate::check_vulkan_vp9`] gives the fuzz target.
pub(crate) fn named(job: &Job) -> Result<([u32; 2], [i32; 3]), DecodeError> {
    let offsets = offsets(job)?;
    let p = std_picture(&job.header, false);
    let pointed = ptr::eq(p.info.p_color_config, &p.color)
        && ptr::eq(p.info.p_loop_filter, &p.loop_filter)
        && ptr::eq(p.info.p_segmentation, &p.segmentation);
    if !pointed {
        return Err(DecodeError::Internal("a VP9 picture's structures moved"));
    }
    Ok((offsets, job.names.map_or([-1; 3], |n| n.map(i32::from))))
}

impl Vp9Job {
    /// The slots of the frames it predicts from, each once, in the order `LAST_FRAME`,
    /// `GOLDEN_FRAME` and `ALTREF_FRAME` first name them.
    fn references(&self) -> Vec<u8> {
        let mut slots = Vec::with_capacity(ffi::REFERENCES_PER_FRAME);
        for slot in self.job.names.iter().flatten() {
            if !slots.contains(slot) {
                slots.push(*slot);
            }
        }
        slots
    }
}

/// Checks a frame of `size`, intra or not, naming references (`named`) of `references`' sizes,
/// against a session whose device decodes pictures from `smallest` and whose pictures are
/// `largest`: the references must match the frame's type, every size fit, and each reference
/// be one the frame may be scaled from (7.2.5: at most twice the frame's size, at least a
/// sixteenth). `pieria-headers` asks that of one reference only; Vulkan Video is given all
/// three, so each must be.
pub(super) fn check_sizes(
    (size, intra, named): ([u32; 2], bool, bool),
    references: &[[u32; 2]],
    (smallest, largest): ([u32; 2], [u32; 2]),
) -> Result<(), DecodeError> {
    if named == intra {
        return Err(DecodeError::Internal(
            "a VP9 frame's references don't match its type",
        ));
    }
    for [w, h] in std::iter::once(size).chain(references.iter().copied()) {
        let ([min_w, min_h], [max_w, max_h]) = (smallest, largest);
        if w > max_w || h > max_h {
            return Err(DecodeError::Unsupported(format!(
                "a {w}x{h} frame is larger than the session's pictures, {max_w}x{max_h}"
            )));
        }
        if w < min_w || h < min_h {
            return Err(DecodeError::Unsupported(format!(
                "a {w}x{h} frame is below the device's smallest, {min_w}x{min_h}"
            )));
        }
    }
    let [fw, fh] = size.map(u64::from);
    let scalable = |r: &[u32; 2]| {
        let [w, h] = r.map(u64::from);
        2 * fw >= w && 2 * fh >= h && fw <= 16 * w && fh <= 16 * h
    };
    if !references.iter().all(scalable) {
        return Err(DecodeError::Unsupported(
            "a VP9 frame naming a reference it may not be scaled from".to_owned(),
        ));
    }
    Ok(())
}

/// The size of the frame last decoded into `slot`.
fn slot_size(session: &Session, slot: u8) -> [u32; 2] {
    session
        .slot_formats
        .get(usize::from(slot))
        .map_or([0, 0], |f| [f.crop[2], f.crop[3]])
}

impl Picture for Vp9Job {
    fn format(&self) -> &Format {
        &self.job.format
    }

    fn slot(&self) -> u8 {
        self.job.slot
    }

    fn bitstream(&self) -> &[u8] {
        &self.job.bitstream
    }

    fn check(&self, session: &Session) -> Result<(), DecodeError> {
        let references = self.references();
        coding::check_slots(session, self.job.slot, &references)?;
        let h = &self.job.header;
        let sizes: Vec<[u32; 2]> = references
            .iter()
            .map(|&slot| slot_size(session, slot))
            .collect();
        check_sizes(
            (h.size, h.intra(), self.job.names.is_some()),
            &sizes,
            (session.caps.answer.min_extent, session.caps.extent),
        )?;
        offsets(&self.job).map(|_| ())
    }

    /// VP9 has no parameter sets: the coding scope binds no session parameters.
    fn hold_parameter_sets(&self, _session: &mut Session) -> Result<(), DecodeError> {
        Ok(())
    }

    fn recorded(&self, session: &Session, source: vk::Buffer, range: u64) -> coding::Recorded {
        let h = &self.job.header;
        let [compressed, tiles] = offsets(&self.job).unwrap_or_default();
        let mut r = Box::new(Recorded {
            picture: std_picture(h, self.use_prev_frame_mvs),
            picture_info: ffi::PictureInfo::default(),
            scope: None,
        });
        r.picture_info = ffi::PictureInfo {
            p_std_picture_info: &r.picture.info,
            reference_name_slot_indices: self.job.names.map_or([-1; 3], |n| n.map(i32::from)),
            uncompressed_header_offset: 0,
            compressed_header_offset: compressed,
            tiles_offset: tiles,
            ..Default::default()
        };
        let references = self.references();
        let slots: Vec<u8> = std::iter::once(self.job.slot)
            .chain(references.iter().copied())
            .collect();
        let extents: Vec<[u32; 2]> = std::iter::once(h.size)
            .chain(references.iter().map(|&slot| slot_size(session, slot)))
            .collect();
        // VP9 has no DPB slot information structure: each slot chains none.
        let dpb_infos = vec![ptr::null(); slots.len()];
        let parts = ScopeParts {
            slots: &slots,
            extents: &extents,
            dpb_infos: &dpb_infos,
            picture: ptr::from_ref(&r.picture_info).cast(),
            source,
            range,
        };
        r.scope = Some(Scope::new(session, &parts));
        coding::Recorded::Vp9(r)
    }
}

#[cfg(test)]
mod tests;
