//! Building VA-API buffers from the front ends' jobs, for the fuzz targets: what each picture's
//! buffers name, as plain values.

use crate::error::DecodeError;
use crate::ffi::hevc::NO_REFERENCE;
use crate::{h264, hevc};

/// The surfaces and bytes one picture's buffers name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// The surface decoded into.
    pub target: u32,
    /// The reference frames' surfaces.
    pub references: Vec<u32>,
    /// The surface of every entry of every slice's lists.
    pub entries: Vec<u32>,
    /// Each slice's NAL unit, as its offset and size in the slice data.
    pub slices: Vec<(u32, u32)>,
}

/// What an H.264 picture's buffers name, slot `s` being surface `surfaces[s]`.
pub fn h264(
    job: &pieria_gpu::decode::Job,
    surfaces: &[u32],
    filled: &[bool],
) -> Result<Named, DecodeError> {
    let b = h264::buffers(job, surfaces, filled, &pieria_core::Limits::default())?;
    let valid = |p: &crate::ffi::h264::Picture| p.flags & crate::ffi::h264::PICTURE_INVALID == 0;
    Ok(Named {
        target: b.picture.curr_pic.picture_id,
        references: b
            .picture
            .reference_frames
            .iter()
            .filter(|p| valid(p))
            .map(|p| p.picture_id)
            .collect(),
        entries: b
            .slices
            .iter()
            .flat_map(|s| s.ref_pic_list0.iter().chain(&s.ref_pic_list1))
            .filter(|p| valid(p))
            .map(|p| p.picture_id)
            .collect(),
        slices: b
            .slices
            .iter()
            .map(|s| (s.slice_data_offset, s.slice_data_size))
            .collect(),
    })
}

/// What an H.265 picture's buffers name, slot `s` being surface `surfaces[s]`, or None where the
/// picture is dropped. An entry indexing no reference frame is refused.
pub fn hevc(
    job: &pieria_gpu::decode::hevc::Job,
    surfaces: &[u32],
) -> Result<Option<Named>, DecodeError> {
    let Some(b) = hevc::buffers(job, surfaces, &pieria_core::Limits::default())? else {
        return Ok(None);
    };
    let frames = &b.picture.reference_frames;
    let mut entries = Vec::new();
    for &e in b
        .slices
        .iter()
        .flat_map(|s| s.ref_pic_list.iter().flatten())
    {
        if e == NO_REFERENCE {
            continue;
        }
        let frame = frames
            .get(usize::from(e))
            .filter(|f| f.flags & crate::ffi::hevc::PICTURE_INVALID == 0)
            .ok_or(DecodeError::Internal(
                "a list entry indexing no reference frame",
            ))?;
        entries.push(frame.picture_id);
    }
    Ok(Some(Named {
        target: b.picture.curr_pic.picture_id,
        references: frames
            .iter()
            .filter(|f| f.flags & crate::ffi::hevc::PICTURE_INVALID == 0)
            .map(|f| f.picture_id)
            .collect(),
        entries,
        slices: b
            .slices
            .iter()
            .map(|s| (s.slice_data_offset, s.slice_data_size))
            .collect(),
    }))
}

/// What an AV1 frame's buffers name, slot `s` being surface `surfaces[s]`: its reference slots'
/// surfaces as references and entries, and each tile as a slice.
pub fn av1(job: &pieria_gpu::decode::av1::Job, surfaces: &[u32]) -> Result<Named, DecodeError> {
    let b = crate::av1::buffers(job, surfaces)?;
    let map = b.picture.ref_frame_map;
    let entries = b
        .picture
        .ref_frame_idx
        .iter()
        .filter(|_| job.names.is_some())
        .filter_map(|&i| map.get(usize::from(i)).copied())
        .collect();
    Ok(Named {
        target: b.picture.current_frame,
        references: map
            .iter()
            .copied()
            .filter(|&s| s != crate::ffi::INVALID_ID)
            .collect(),
        entries,
        slices: b
            .tiles
            .iter()
            .map(|t| (t.slice_data_offset, t.slice_data_size))
            .collect(),
    })
}
