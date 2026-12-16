//! VP9's VA-API buffers for one frame, built from the front end's [`Job`] as plain values: the
//! picture parameters, with the eight reference slots' surfaces, and the one slice parameter
//! buffer, which covers the whole frame and gives each segment's quantizer and loop filter
//! values. The driver reads the compressed header and the tiles from the frame's bytes and keeps
//! the probability contexts itself. Nothing here calls libva, so all of it is tested and fuzzed
//! without a GPU; every surface and size a buffer names is checked here against the job before
//! it can reach a driver.

use pieria_gpu::decode::vp9::Job;
use pieria_headers::vp9::{
    FrameHeader, MAX_SEGMENTS, SEG_LVL_REF_FRAME, SEG_LVL_SKIP, ac_q, dc_q, filter_levels,
    segment_qindex,
};

use crate::error::DecodeError;
use crate::ffi::vp9::{PictureParameterBuffer, SegmentParameter, SliceParameterBuffer};
use crate::ffi::{INVALID_ID, SLICE_DATA_FLAG_ALL};

/// The buffers that decode one VP9 frame.
#[derive(Debug, Clone)]
pub(crate) struct Buffers {
    pub(crate) picture: PictureParameterBuffer,
    pub(crate) slice: SliceParameterBuffer,
}

/// The buffers for `job`, where slot `s` is the surface `surfaces[s]`. Refused where the job
/// names a slot without a surface, an inter frame names an empty reference slot, or a size
/// doesn't fit its field.
pub(crate) fn buffers(job: &Job, surfaces: &[u32]) -> Result<Buffers, DecodeError> {
    let surface = |slot: u8| {
        surfaces
            .get(usize::from(slot))
            .copied()
            .ok_or(DecodeError::Internal("a slot past the surfaces"))
    };
    surface(job.slot)?;
    let h = &job.header;
    let mut reference_frames = [INVALID_ID; 8];
    for (entry, picture) in reference_frames.iter_mut().zip(job.pictures) {
        if let Some(slot) = picture {
            *entry = surface(slot)?;
        }
    }
    if !h.intra()
        && h.ref_frame_idx
            .iter()
            .any(|&i| reference_frames.get(usize::from(i)) == Some(&INVALID_ID))
    {
        return Err(DecodeError::Internal(
            "a VP9 frame naming an empty reference slot",
        ));
    }
    let size = |s: u32| {
        u16::try_from(s).map_err(|_| {
            DecodeError::Unsupported("a VP9 frame over 65,535 samples wide or high".to_owned())
        })
    };
    let [width, height] = h.size;
    let picture = PictureParameterBuffer {
        frame_width: size(width)?,
        frame_height: size(height)?,
        reference_frames,
        pic_fields: pic_fields(h),
        filter_level: h.loop_filter.level,
        sharpness_level: h.loop_filter.sharpness,
        log2_tile_rows: h.tile_rows_log2,
        log2_tile_columns: h.tile_cols_log2,
        frame_header_length_in_bytes: u8::try_from(h.uncompressed_size)
            .map_err(|_| DecodeError::Internal("a VP9 uncompressed header over 255 bytes"))?,
        first_partition_size: h.compressed_size,
        mb_segment_tree_probs: h.segmentation.tree_probs,
        segment_pred_probs: h.segmentation.pred_probs,
        profile: h.profile,
        bit_depth: h.color.bit_depth,
        va_reserved: [0; 8],
    };
    let mut slice = SliceParameterBuffer {
        slice_data_size: u32::try_from(job.bitstream.len())
            .map_err(|_| DecodeError::Internal("a VP9 frame over 4 GiB"))?,
        slice_data_offset: 0,
        slice_data_flag: SLICE_DATA_FLAG_ALL,
        ..SliceParameterBuffer::default()
    };
    // Without segmentation only the first segment's values are given; the others stay 0.
    let segments = if h.segmentation.enabled {
        MAX_SEGMENTS
    } else {
        1
    };
    for (s, param) in slice.seg_param.iter_mut().enumerate().take(segments) {
        *param = segment(h, s)?;
    }
    Ok(Buffers { picture, slice })
}

/// Packs `fields` (value, width) into a `u32` from the lowest bit up.
fn bits(fields: &[(u32, u32)]) -> u32 {
    let mut out = 0;
    let mut at = 0;
    for &(value, width) in fields {
        out |= (value & ((1 << width) - 1)) << at;
        at += width;
    }
    out
}

/// `pic_fields`, in `va_dec_vp9.h`'s order: the header's flags, the references' reference slots
/// and sign biases, and `Lossless`.
fn pic_fields(h: &FrameHeader) -> u32 {
    let on = u32::from;
    let [x, y] = h.color.subsampling;
    let [_, last, golden, altref] = h.ref_frame_sign_bias;
    let [last_idx, golden_idx, altref_idx] = h.ref_frame_idx.map(u32::from);
    let s = &h.segmentation;
    bits(&[
        (on(x), 1),
        (on(y), 1),
        (on(!h.key_frame), 1),
        (on(h.show_frame), 1),
        (on(h.error_resilient_mode), 1),
        (on(h.intra_only), 1),
        (on(h.allow_high_precision_mv), 1),
        (u32::from(h.interpolation_filter), 3),
        (on(h.frame_parallel_decoding_mode), 1),
        (u32::from(h.reset_frame_context), 2),
        (on(h.refresh_frame_context), 1),
        (u32::from(h.frame_context_idx), 2),
        (on(s.enabled), 1),
        (on(s.temporal_update), 1),
        (on(s.update_map), 1),
        (last_idx, 3),
        (on(last), 1),
        (golden_idx, 3),
        (on(golden), 1),
        (altref_idx, 3),
        (on(altref), 1),
        (on(h.quantization.lossless()), 1),
    ])
}

/// Segment `s`'s parameters: its reference and skip features, its loop filter levels (8.8.1)
/// and its quantizers (8.6.1).
fn segment(h: &FrameHeader, s: usize) -> Result<SegmentParameter, DecodeError> {
    let seg = &h.segmentation;
    let enabled = |feature: usize| {
        seg.enabled
            && seg
                .feature_enabled
                .get(s)
                .and_then(|f| f.get(feature))
                .copied()
                .unwrap_or(false)
    };
    let reference = seg
        .feature_data
        .get(s)
        .and_then(|d| d.get(SEG_LVL_REF_FRAME))
        .copied()
        .unwrap_or(0);
    let flags = u32::from(enabled(SEG_LVL_REF_FRAME))
        | (u32::try_from(reference & 3).unwrap_or(0) << 1)
        | (u32::from(enabled(SEG_LVL_SKIP)) << 3);
    let q = i32::from(segment_qindex(h, s));
    let depth = h.color.bit_depth;
    let quant = |v: Option<u16>| {
        v.and_then(|v| i16::try_from(v).ok())
            .ok_or_else(|| DecodeError::Unsupported("VP9 other than 8 or 10 bits".to_owned()))
    };
    let qz = &h.quantization;
    Ok(SegmentParameter {
        segment_flags: u16::try_from(flags).unwrap_or(0),
        filter_level: filter_levels(h, s),
        luma_ac_quant_scale: quant(ac_q(depth, q))?,
        luma_dc_quant_scale: quant(dc_q(depth, q + i32::from(qz.delta_q_y_dc)))?,
        chroma_ac_quant_scale: quant(ac_q(depth, q + i32::from(qz.delta_q_uv_ac)))?,
        chroma_dc_quant_scale: quant(dc_q(depth, q + i32::from(qz.delta_q_uv_dc)))?,
        va_reserved: [0; 4],
    })
}

impl crate::decoder::FrontEnd for pieria_gpu::decode::vp9::Stream {
    type Job = Job;

    fn new(limits: &pieria_core::Limits) -> Self {
        Self::new(limits)
    }

    fn push(
        &mut self,
        unit: &[u8],
        steps: &mut Vec<pieria_gpu::decode::vp9::Vp9Step>,
    ) -> Result<(), DecodeError> {
        Ok(self.push(unit, steps)?)
    }

    /// Nothing waits at a VP9 stream's end: each frame shown is put out as it is decoded.
    fn finish(
        &mut self,
        _steps: &mut Vec<pieria_gpu::decode::vp9::Vp9Step>,
    ) -> Result<(), DecodeError> {
        Ok(())
    }

    fn stats(&self) -> pieria_gpu::decode::Stats {
        self.stats()
    }

    fn set_tag(&mut self, tag: Option<u64>) {
        self.set_tag(tag);
    }
}

impl crate::decoder::Picture for Job {
    fn format(&self) -> &pieria_gpu::decode::Format {
        &self.format
    }

    fn slot(&self) -> u8 {
        self.slot
    }

    /// Profile 0, or profile 2 for 10 bits.
    fn profiles(format: &pieria_gpu::decode::Format) -> Result<&'static [i32], DecodeError> {
        use crate::ffi::profile::{VP9_PROFILE_0, VP9_PROFILE_2};
        match format.profile_idc {
            0 => Ok(&[VP9_PROFILE_0]),
            2 => Ok(&[VP9_PROFILE_2]),
            _ => Err(DecodeError::Unsupported(
                "VP9 profiles other than 0 and 2".to_owned(),
            )),
        }
    }

    /// A key frame refreshes every reference slot, so a session of another size, bit depth or
    /// profile may take over at one.
    fn restarts(&self) -> bool {
        self.header.key_frame
    }

    fn fixed_profile() -> bool {
        true
    }

    fn submit(
        &self,
        session: &mut crate::sys::Session,
        _filled: &[bool],
    ) -> Result<crate::decoder::Submitted, DecodeError> {
        let b = buffers(self, session.surfaces())?;
        session.decode_vp9(usize::from(self.slot), &b, &self.bitstream)?;
        Ok(crate::decoder::Submitted::Decoded)
    }
}

#[cfg(test)]
mod tests;
