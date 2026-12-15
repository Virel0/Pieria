//! VC-1's VA-API buffers for one picture, built from the front end's [`Job`] as plain values:
//! the picture parameters, the bitplanes the header coded, and each slice's parameters. Nothing
//! here calls libva, so all of it is tested and fuzzed without a GPU; every surface and offset a
//! buffer names is checked here against the job before it can reach a driver.

use pieria_gpu::decode::vc1::{Job, Slice};
use pieria_headers::vc1::{FrameCoding, PictureHeader, PictureType, Plane};

use crate::error::DecodeError;
use crate::ffi::vc1::{PictureParameterBuffer, SliceParameterBuffer};
use crate::ffi::{INVALID_ID, SLICE_DATA_FLAG_ALL};

/// The buffers that decode one VC-1 picture.
#[derive(Debug, Clone)]
pub(crate) struct Buffers {
    pub(crate) picture: PictureParameterBuffer,
    /// The bitplane buffer, where the header coded a bitplane other than raw.
    pub(crate) bitplanes: Option<Vec<u8>>,
    pub(crate) slices: Vec<SliceParameterBuffer>,
}

/// The buffers for `job`, where slot `s` is the surface `surfaces[s]`. Refused where the job
/// names a slot without a surface, or a slice that isn't inside its bitstream.
pub(crate) fn buffers(job: &Job, surfaces: &[u32]) -> Result<Buffers, DecodeError> {
    let surface = |slot: u8| {
        surfaces
            .get(usize::from(slot))
            .copied()
            .ok_or(DecodeError::Internal("a slot past the surfaces"))
    };
    surface(job.slot)?;
    let reference = |slot: Option<u8>| slot.map_or(Ok(INVALID_ID), surface);
    let mut picture = picture_parameters(job);
    picture.forward_reference_picture = reference(job.forward)?;
    picture.backward_reference_picture = reference(job.backward)?;
    let (cols, rows) = job.coding.macroblocks();
    let macroblocks = usize::try_from(u64::from(cols) * u64::from(rows))
        .map_err(|_| DecodeError::Internal("a picture of too many macroblocks"))?;
    let bitplanes = bitplanes(&job.header, macroblocks, &mut picture);
    let mut slices = Vec::with_capacity(job.slices.len());
    for s in &job.slices {
        slices.push(slice_parameters(s, job.bitstream.len())?);
    }
    if slices.is_empty() {
        return Err(DecodeError::Internal("a VC-1 picture of no slices"));
    }
    Ok(Buffers {
        picture,
        bitplanes,
        slices,
    })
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

/// The picture parameters, without the references. The entry point's range mapping isn't
/// handed on: the driver keeps the picture as decoded, the reference it is (clause 5.6), and
/// Pieria scales the picture it puts out.
fn picture_parameters(job: &Job) -> PictureParameterBuffer {
    let (c, h, e) = (&job.coding, &job.header, &job.entry);
    let on = u32::from;
    let (scale, shift) = h.intensity.unwrap_or((0, 0));
    let d = &h.dquant;
    PictureParameterBuffer {
        forward_reference_picture: INVALID_ID,
        backward_reference_picture: INVALID_ID,
        inloop_decoded_picture: INVALID_ID,
        sequence_fields: bits(&[
            (on(c.pulldown), 1),
            (on(c.interlace), 1),
            (on(c.frame_counter), 1),
            (on(c.frame_interpolation), 1),
            (on(c.psf), 1),
            (on(c.multires), 1),
            (on(c.overlap), 1),
            (on(c.sync_marker), 1),
            (on(c.range_reduction), 1),
            (u32::from(c.max_b_frames), 3),
            (u32::from(c.profile.number()), 2),
        ]),
        coded_width: u16::try_from(c.size.0).unwrap_or(0),
        coded_height: u16::try_from(c.size.1).unwrap_or(0),
        entrypoint_fields: bits(&[
            (on(e.broken_link), 1),
            (on(e.closed_entry), 1),
            (on(c.panscan), 1),
            (on(c.loop_filter), 1),
        ]),
        conditional_overlap_flag: h.condover,
        fast_uvmc_flag: u8::from(c.fast_uv_mc),
        range_mapping_fields: 0,
        b_picture_fraction: h.bfraction,
        cbp_table: h.cbptab,
        mb_mode_table: h.mbmodetab,
        range_reduction_frame: u8::from(h.range_reduced),
        rounding_control: u8::from(h.rounding),
        post_processing: h.postproc,
        picture_resolution_index: h.respic,
        luma_scale: scale,
        luma_shift: shift,
        picture_fields: bits(&[
            (picture_type(h.kind), 3),
            (on(h.fcm == FrameCoding::FrameInterlace), 3),
            (on(h.tff), 1),
            (1, 1), // a frame is its own first field
            (on(h.intensity.is_some()), 1),
        ]),
        raw_coding: 0,
        bitplane_present: 0,
        reference_fields: bits(&[(on(c.refdist), 1)]),
        mv_fields: bits(&[
            (h.mv_mode as u32, 3),
            (h.mv_mode2 as u32, 3),
            (u32::from(h.mvtab), 3),
            (u32::from(h.two_mv_bp_tab), 2),
            (on(h.four_mv_switch), 1),
            (u32::from(h.four_mv_bp_tab), 2),
            (on(c.extended_mv), 1),
            (u32::from(h.mvrange), 2),
            (on(c.extended_dmv), 1),
            (u32::from(h.dmvrange), 2),
        ]),
        pic_quantizer_fields: bits(&[
            (u32::from(c.dquant), 2),
            (u32::from(c.quantizer), 2),
            (on(h.halfqp), 1),
            (u32::from(h.pquant), 5),
            (on(h.uniform), 1),
            (on(d.in_frame), 1),
            (u32::from(d.profile), 2),
            (u32::from(d.single_edge), 2),
            (u32::from(d.double_edge), 2),
            (on(d.bilevel), 1),
            (u32::from(d.alt_pquant), 5),
        ]),
        transform_fields: bits(&[
            (on(c.vstransform), 1),
            (on(h.ttmbf), 1),
            (u32::from(h.ttfrm), 2),
            (u32::from(h.transacfrm), 2),
            (u32::from(h.transacfrm2), 2),
            (on(h.transdctab), 1),
        ]),
        ..PictureParameterBuffer::default()
    }
}

/// `PTYPE` as VA-API numbers picture types: I 0, P 1, B 2, BI 3, skipped 4.
fn picture_type(kind: PictureType) -> u32 {
    match kind {
        PictureType::I => 0,
        PictureType::P => 1,
        PictureType::B => 2,
        PictureType::Bi => 3,
        PictureType::Skipped => 4,
    }
}

/// The bitplanes `h` coded other than raw, a nibble for each macroblock in raster order (the
/// first in the low nibble), its three low bits by `va/va.h`'s table for the picture's type
/// from bit 2 down: `OVERFLAGS`, `ACPRED`, `FIELDTX` in I and BI pictures, `MVTYPEMB` (or
/// `FORWARDMB`), `SKIPMB`, `DIRECTMB` in P and B pictures. The flags saying which are there and
/// which are raw are set in `picture`. None where no bitplane is coded so.
///
/// An I or BI picture's bits are handed on complemented: Intel's driver decoded such pictures
/// as ffmpeg does only so (`docs/observations/vaapi-vc1-decode.md`).
fn bitplanes(
    h: &PictureHeader,
    macroblocks: usize,
    picture: &mut PictureParameterBuffer,
) -> Option<Vec<u8>> {
    let p = &h.planes;
    // The flags' order: MVTYPEMB, DIRECTMB, SKIPMB, FIELDTX, FORWARDMB, ACPRED, OVERFLAGS.
    let flagged = [
        &p.mvtypemb,
        &p.directmb,
        &p.skipmb,
        &p.fieldtx,
        &None,
        &p.acpred,
        &p.overflags,
    ];
    for (bit, plane) in flagged.iter().enumerate() {
        match plane {
            Some(Plane::Raw) => picture.raw_coding |= 1 << bit,
            Some(Plane::Bits(_)) => picture.bitplane_present |= 1 << bit,
            None => {}
        }
    }
    if picture.bitplane_present == 0 {
        return None;
    }
    let intra = matches!(h.kind, PictureType::I | PictureType::Bi);
    let order = if intra {
        [&p.overflags, &p.acpred, &p.fieldtx]
    } else {
        [&p.mvtypemb, &p.skipmb, &p.directmb]
    };
    let flip = u8::from(intra);
    let mut out = vec![0u8; macroblocks.div_ceil(2)];
    for n in 0..macroblocks {
        let mut nibble = 0u8;
        for (plane, bit) in order.iter().zip([2, 1, 0]) {
            if let Some(Plane::Bits(b)) = plane
                && b.get(n).map(|v| v ^ flip) == Some(1)
            {
                nibble |= 1 << bit;
            }
        }
        if let Some(byte) = out.get_mut(n / 2) {
            *byte |= nibble << (4 * (n % 2));
        }
    }
    Some(out)
}

/// One slice's parameters, checked to lie inside data of `length` bytes: its bytes after the
/// start code as stored, and where its macroblocks start, counted with the emulation prevention
/// bytes taken out (`docs/observations/vaapi-vc1-decode.md`).
fn slice_parameters(s: &Slice, length: usize) -> Result<SliceParameterBuffer, DecodeError> {
    let end = u64::from(s.offset) + u64::from(s.size);
    if s.size == 0 || end > length as u64 || s.header_bits > u64::from(s.size) * 8 {
        return Err(DecodeError::Internal("a VC-1 slice outside its data"));
    }
    Ok(SliceParameterBuffer {
        slice_data_size: s.size,
        slice_data_offset: s.offset,
        slice_data_flag: SLICE_DATA_FLAG_ALL,
        macroblock_offset: u32::try_from(s.header_bits)
            .map_err(|_| DecodeError::Internal("a VC-1 slice header past 4 GiB"))?,
        slice_vertical_position: u32::from(s.row),
        va_reserved: [0; 4],
    })
}

impl crate::decoder::FrontEnd for pieria_gpu::decode::vc1::Stream {
    type Job = Job;

    fn new(limits: &pieria_core::Limits) -> Self {
        Self::new(limits)
    }

    fn push(
        &mut self,
        unit: &[u8],
        steps: &mut Vec<pieria_gpu::decode::vc1::Vc1Step>,
    ) -> Result<(), DecodeError> {
        Ok(self.push(unit, steps)?)
    }

    fn finish(
        &mut self,
        steps: &mut Vec<pieria_gpu::decode::vc1::Vc1Step>,
    ) -> Result<(), DecodeError> {
        Ok(self.finish(steps)?)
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

    /// Simple profile streams decode as Simple or Main, whichever the driver lists first in
    /// that order; Main and Advanced as themselves.
    fn profiles(format: &pieria_gpu::decode::Format) -> Result<&'static [i32], DecodeError> {
        use crate::ffi::profile::{VC1_ADVANCED, VC1_MAIN, VC1_SIMPLE};
        Ok(match format.profile_idc {
            0 => &[VC1_SIMPLE, VC1_MAIN],
            1 => &[VC1_MAIN],
            _ => &[VC1_ADVANCED],
        })
    }

    fn submit(
        &self,
        session: &mut crate::sys::Session,
        _filled: &[bool],
    ) -> Result<crate::decoder::Submitted, DecodeError> {
        let b = buffers(self, session.surfaces())?;
        session.decode_vc1(usize::from(self.slot), &b, &self.bitstream)?;
        Ok(crate::decoder::Submitted::Decoded)
    }

    fn range_map(&self) -> Option<[Option<u8>; 2]> {
        let map = [self.entry.range_map_y, self.entry.range_map_uv];
        (map != [None, None]).then_some(map)
    }
}

#[cfg(test)]
mod tests;
