//! Building VA-API buffers from the front ends' jobs, for the fuzz targets: what each picture's
//! buffers name, as plain values.

use crate::error::DecodeError;
use crate::ffi::hevc::NO_REFERENCE;
use crate::{h264, hevc, mpeg2, vc1, vp9};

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

/// What a VC-1 picture's buffers name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vc1Named {
    /// The forward and backward reference surfaces, `u32::MAX` for none.
    pub references: [u32; 2],
    /// The bitplane buffer's length, if there is one.
    pub bitplanes: Option<usize>,
    /// Each slice's data offset, size and macroblock offset in bits.
    pub slices: Vec<(u32, u32, u32)>,
}

/// What a VC-1 picture's buffers name, slot `s` being surface `surfaces[s]`.
pub fn vc1(job: &pieria_gpu::decode::vc1::Job, surfaces: &[u32]) -> Result<Vc1Named, DecodeError> {
    let b = vc1::buffers(job, surfaces)?;
    Ok(Vc1Named {
        references: [
            b.picture.forward_reference_picture,
            b.picture.backward_reference_picture,
        ],
        bitplanes: b.bitplanes.as_ref().map(Vec::len),
        slices: b
            .slices
            .iter()
            .map(|s| (s.slice_data_offset, s.slice_data_size, s.macroblock_offset))
            .collect(),
    })
}

/// What an MPEG-2 picture's buffers name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mpeg2Named {
    /// The forward and backward reference surfaces, `u32::MAX` for none.
    pub references: [u32; 2],
    /// Each slice's data offset, size and macroblock offset in bits.
    pub slices: Vec<(u32, u32, u32)>,
}

/// What an MPEG-2 picture's buffers name, slot `s` being surface `surfaces[s]`.
pub fn mpeg2(job: &pieria_mpeg2::jobs::Job, surfaces: &[u32]) -> Result<Mpeg2Named, DecodeError> {
    let b = mpeg2::buffers(job, surfaces)?;
    Ok(Mpeg2Named {
        references: [
            b.picture.forward_reference_picture,
            b.picture.backward_reference_picture,
        ],
        slices: b
            .slices
            .iter()
            .map(|s| (s.slice_data_offset, s.slice_data_size, s.macroblock_offset))
            .collect(),
    })
}

/// What a VP9 frame's buffers name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vp9Named {
    /// The surface of each reference slot, `u32::MAX` for none.
    pub references: [u32; 8],
    /// The frame's data size, and the lengths of its uncompressed and compressed headers.
    pub sizes: (u32, u32, u32),
}

/// What a VP9 frame's buffers name, slot `s` being surface `surfaces[s]`.
pub fn vp9(job: &pieria_gpu::decode::vp9::Job, surfaces: &[u32]) -> Result<Vp9Named, DecodeError> {
    let b = vp9::buffers(job, surfaces)?;
    Ok(Vp9Named {
        references: b.picture.reference_frames,
        sizes: (
            b.slice.slice_data_size,
            u32::from(b.picture.frame_header_length_in_bytes),
            u32::from(b.picture.first_partition_size),
        ),
    })
}
