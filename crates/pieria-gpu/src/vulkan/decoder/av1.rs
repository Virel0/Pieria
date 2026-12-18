//! AV1's part of a decoder: the sequence header in the session parameters, and its own
//! structures for a decode (`StdVideoDecodeAV1PictureInfo`, `StdVideoDecodeAV1ReferenceInfo` and
//! their Vulkan wrappers, the tiles' offsets and sizes), kept with the decode's [`Scope`] until
//! the GPU is done with them.
//!
//! Each frame's bitstream is its OBUs from its frame header to its last tile, so its frame
//! header is at offset 0; the driver reads each tile from its offset and size.

mod header;

use std::ptr;
use std::sync::Arc;

use ash::vk;
use ash::vk::native as std_video;
use pieria_core::Limits;

use self::header::{StdPicture, std_picture, std_sequence};
use super::coding::{self, Scope, ScopeParts};
use super::{FrontEnd, Picture, Session};
use crate::decode::av1::{self as front, Job, ReferenceInfo, TileData};
use crate::decode::{DecodeError, Format, Stats};

/// The most tile columns and rows AV1 allows (`MAX_TILE_COLS`, `MAX_TILE_ROWS`).
const MOST_TILES_ACROSS: usize = 64;
/// The highest `seq_level_idx` naming a level (7.3); 31 names none.
const HIGHEST_LEVEL: u8 = 23;
/// `seq_level_idx` for a stream with no level constraints.
const NO_LEVEL: u8 = 31;

/// `StdVideoAV1Level` for `seq_level_idx`, which numbers levels the same way: None for an index
/// AV1 leaves unnamed. A stream of no level (31) asks for none, so it passes as the lowest; the
/// device's sizes and slots, checked besides, say whether it decodes it.
pub(super) fn std_level(seq_level_idx: u8) -> Option<u32> {
    match seq_level_idx {
        0..=HIGHEST_LEVEL => Some(u32::from(seq_level_idx)),
        NO_LEVEL => Some(0),
        _ => None,
    }
}

impl Session {
    /// Makes the session parameters hold the sequence header `job` is decoded under: new
    /// parameters once the GPU is done with the old, as AV1's can't be updated.
    fn hold_av1_sequence(&mut self, job: &Job) -> Result<(), DecodeError> {
        let held = self
            .parameters
            .av1
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(s, &job.sequence) || **s == *job.sequence);
        if held && self.parameters.handle != vk::VideoSessionParametersKHR::null() {
            return Ok(());
        }
        let sequence = std_sequence(&job.sequence);
        let mut av1 = vk::VideoDecodeAV1SessionParametersCreateInfoKHR {
            p_std_sequence_header: &sequence.header,
            ..Default::default()
        };
        // The header and what it points to live in `sequence` until the call returns.
        self.replace_parameters(&mut av1)?;
        self.parameters.av1 = Some(Arc::clone(&job.sequence));
        Ok(())
    }
}

/// Every structure one AV1 decode names: its codec's, and its [`Scope`].
pub(crate) struct Recorded {
    picture: Box<StdPicture>,
    tile_offsets: Vec<u32>,
    tile_sizes: Vec<u32>,
    /// The frame's slot, then each reference's.
    std_slots: Vec<std_video::StdVideoDecodeAV1ReferenceInfo>,
    dpb_infos: Vec<vk::VideoDecodeAV1DpbSlotInfoKHR<'static>>,
    picture_info: vk::VideoDecodeAV1PictureInfoKHR<'static>,
    scope: Option<Scope>,
}

impl Recorded {
    /// The decode's scope.
    pub(super) fn scope(&self) -> Option<&Scope> {
        self.scope.as_ref()
    }
}

/// A slot's frame as `StdVideoDecodeAV1ReferenceInfo` describes it.
fn std_reference(info: &ReferenceInfo) -> std_video::StdVideoDecodeAV1ReferenceInfo {
    let mut flags = std_video::StdVideoDecodeAV1ReferenceInfoFlags {
        _bitfield_align_1: [],
        _bitfield_1: std_video::__BindgenBitfieldUnit::new([0; 4]),
    };
    flags.set_disable_frame_end_update_cdf(info.disable_frame_end_update_cdf.into());
    flags.set_segmentation_enabled(info.segmentation_enabled.into());
    std_video::StdVideoDecodeAV1ReferenceInfo {
        flags,
        frame_type: info.frame_type,
        RefFrameSignBias: info.ref_frame_sign_bias,
        OrderHint: info.order_hint,
        SavedOrderHints: info.saved_order_hints,
    }
}

/// Checks the tiles against the frame's layout and its bitstream: as many as the layout has,
/// within AV1's 64 columns and 64 rows, each of some bytes inside the bitstream, which Vulkan's
/// 32-bit offsets reach; and the layout's arrays as long as the headers read them.
fn check_tiles(job: &Job) -> Result<(), DecodeError> {
    let t = &job.header.tile_info;
    let (cols, rows) = (usize::from(t.tile_cols), usize::from(t.tile_rows));
    let length = job.bitstream.len();
    let inside = |d: &TileData| {
        d.offset > 0
            && d.size > 0
            && usize::try_from(u64::from(d.offset) + u64::from(d.size)).is_ok_and(|e| e <= length)
    };
    if !(1..=MOST_TILES_ACROSS).contains(&cols)
        || !(1..=MOST_TILES_ACROSS).contains(&rows)
        || job.tiles.len() != cols * rows
        || t.mi_col_starts.len() != cols + 1
        || t.mi_row_starts.len() != rows + 1
        || t.width_in_sbs_minus_1.len() != cols
        || t.height_in_sbs_minus_1.len() != rows
        || u32::try_from(length).is_err()
        || !job.tiles.iter().all(inside)
    {
        return Err(DecodeError::Internal("tiles past the frame's bitstream"));
    }
    Ok(())
}

/// Checks a picture of `size` fits the session's pictures and the device's smallest.
pub(super) fn check_size(session: &Session, size: [u32; 2]) -> Result<(), DecodeError> {
    let [min_w, min_h] = session.caps.answer.min_extent;
    let [max_w, max_h] = session.caps.extent;
    let [w, h] = size;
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
    Ok(())
}

impl Picture for Job {
    fn format(&self) -> &Format {
        &self.format
    }

    fn slot(&self) -> u8 {
        self.slot
    }

    fn bitstream(&self) -> &[u8] {
        &self.bitstream
    }

    fn check(&self, session: &Session) -> Result<(), DecodeError> {
        let slots: Vec<u8> = self.references.iter().map(|r| r.slot).collect();
        coding::check_slots(session, self.slot, &slots)?;
        if self
            .names
            .iter()
            .flatten()
            .any(|name| !slots.contains(name))
        {
            return Err(DecodeError::Internal("a reference named past the frame's"));
        }
        check_size(session, self.setup.size)?;
        for r in &self.references {
            check_size(session, r.info.size)?;
        }
        check_tiles(self)
    }

    fn hold_parameter_sets(&self, session: &mut Session) -> Result<(), DecodeError> {
        session.hold_av1_sequence(self)
    }

    fn recorded(&self, session: &Session, source: vk::Buffer, range: u64) -> coding::Recorded {
        let references = self.references.iter().map(|r| std_reference(&r.info));
        let mut r = Box::new(Recorded {
            picture: std_picture(&self.header, self.sequence.use_128x128_superblock),
            tile_offsets: self.tiles.iter().map(|t| t.offset).collect(),
            tile_sizes: self.tiles.iter().map(|t| t.size).collect(),
            std_slots: std::iter::once(std_reference(&self.setup))
                .chain(references)
                .collect(),
            dpb_infos: Vec::new(),
            picture_info: vk::VideoDecodeAV1PictureInfoKHR::default(),
            scope: None,
        });
        r.dpb_infos = r
            .std_slots
            .iter()
            .map(|s| vk::VideoDecodeAV1DpbSlotInfoKHR {
                p_std_reference_info: s,
                ..Default::default()
            })
            .collect();
        let names = self.names.map_or([-1; 7], |names| names.map(i32::from));
        r.picture_info = vk::VideoDecodeAV1PictureInfoKHR {
            p_std_picture_info: &r.picture.info,
            reference_name_slot_indices: names,
            frame_header_offset: 0,
            tile_count: u32::try_from(r.tile_offsets.len()).unwrap_or(0),
            p_tile_offsets: r.tile_offsets.as_ptr(),
            p_tile_sizes: r.tile_sizes.as_ptr(),
            ..Default::default()
        };
        let slots: Vec<u8> = std::iter::once(self.slot)
            .chain(self.references.iter().map(|r| r.slot))
            .collect();
        let extents: Vec<[u32; 2]> = std::iter::once(self.setup.size)
            .chain(self.references.iter().map(|r| r.info.size))
            .collect();
        let dpb_infos: Vec<*const std::ffi::c_void> = r
            .dpb_infos
            .iter()
            .map(|d| ptr::from_ref(d).cast())
            .collect();
        let parts = ScopeParts {
            slots: &slots,
            extents: &extents,
            dpb_infos: &dpb_infos,
            picture: ptr::from_ref(&r.picture_info).cast(),
            source,
            range,
        };
        r.scope = Some(Scope::new(session, &parts));
        coding::Recorded::Av1(r)
    }
}

impl FrontEnd for front::Stream {
    type Job = front::Job;
    fn new(limits: &Limits) -> Self {
        front::Stream::new(limits)
    }
    fn push(&mut self, unit: &[u8], steps: &mut Vec<front::Av1Step>) -> Result<(), DecodeError> {
        front::Stream::push(self, unit, steps)
    }
    /// Nothing waits at the end: each frame shown is read out as it comes.
    fn finish(&mut self, _steps: &mut Vec<front::Av1Step>) {}
    fn stats(&self) -> Stats {
        front::Stream::stats(self)
    }
    fn set_tag(&mut self, tag: Option<u64>) {
        front::Stream::set_tag(self, tag);
    }
}

#[cfg(test)]
mod tests;
