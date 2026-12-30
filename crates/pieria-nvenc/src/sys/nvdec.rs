//! Decoding through NVDEC: [`Nvdec`] loads `libnvcuvid.so.1`, asks what the GPU decodes, creates a
//! decoder in a CUDA context ([`Context`]), decodes pictures into its surfaces and copies them out to
//! host memory, or into pictures that stay on the GPU ([`Target`]). Every value the driver hands back
//! is checked before it is used: the decoder handle, each mapped surface's address and row pitch, and every status.
//! Everything is freed by `Drop`, on every path: a mapped surface is unmapped before its call
//! returns, then the decoder is destroyed with its context current, then the context if nothing else
//! holds it.

use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;

use pieria_core::Limits;

use super::context::Context;
use super::load::{Cuvid, load};
use super::picture::{GpuPicture, Pool, Shape};
use super::{CUDA_LIBRARY, MAX_PITCH, cuda_ok};
use crate::Error;
use crate::ffi::cuda;
use crate::ffi::cuvid::{self, Av1PicParams, CodecSpecific, PicParams, Vc1PicParams, Vp9PicParams};
use crate::nvdec::{starts_inside, tiles_inside};

const CUVID_LIBRARY: &str = "libnvcuvid.so.1";

const NO_SURFACE: Error =
    Error::Driver("cuvidMapVideoFrame64 gave no surface or a pitch out of bounds");

/// What NVDEC decodes for one codec and bit depth, as `cuvidGetDecoderCaps` answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Caps {
    /// The smallest coded width and height.
    pub(crate) min: [u32; 2],
    /// The largest coded width and height.
    pub(crate) max: [u32; 2],
    /// The most macroblocks (16x16 samples) a coded picture may have.
    pub(crate) max_macroblocks: u32,
    /// Whether it puts out the format Pieria hands on: NV12 at 8 bits, P016 at 10.
    pub(crate) output: bool,
}

/// One picture for [`Nvdec::decode`], as `CUVIDPICPARAMS` takes it.
pub(crate) struct Submission<'a> {
    /// The surface to decode into, also the picture's index.
    pub(crate) slot: u8,
    /// The frame's width and height in macroblocks (`PicWidthInMbs`, `FrameHeightInMbs`).
    pub(crate) macroblocks: [u32; 2],
    /// Whether it is kept as a reference, and whether it is intra coded.
    pub(crate) reference: bool,
    pub(crate) intra: bool,
    /// Its bitstream, and where each slice lies in it: for AV1's tiles, `slices` entries of
    /// two offsets each (the first byte and the byte after the last); for VC-1's slices, one
    /// each (the first byte).
    pub(crate) bitstream: &'a [u8],
    pub(crate) slices: u32,
    pub(crate) offsets: &'a [u32],
    pub(crate) codec: Params,
}

/// The codec's picture parameters.
pub(crate) enum Params {
    Av1(Box<Av1PicParams>),
    Vc1(Vc1PicParams),
    Vp9(Box<Vp9PicParams>),
}

/// How a decoder puts its pictures out where they stay on the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Target {
    /// How much of its surfaces is shown, from their top left corner: even.
    pub(crate) shown: [u32; 2],
    /// The size NVDEC scales that to: even.
    pub(crate) size: [u32; 2],
    /// Whether they come as P010: never of 8 bits. Of 10, others are narrowed to NV12 after NVDEC,
    /// which was seen not to put them out so (`docs/observations/nvdec-kept-pictures.md`).
    pub(crate) ten_bit: bool,
}

/// An NVDEC decoder on one CUDA device.
pub(crate) struct Nvdec {
    cuvid: Cuvid,
    /// It keeps NVDEC's library loaded too.
    context: Context,
    decoder: *mut c_void,
    name: String,
    /// The width and height it puts pictures out at, its surfaces' or the [`Target`]'s, and bytes per
    /// sample, once the decoder is created.
    output: [u32; 2],
    sample_bytes: usize,
    surfaces: u8,
    /// Where the pictures that stay on the GPU come from.
    pool: Option<Arc<Pool>>,
}

/// Whether NVIDIA's libraries for NVDEC, `libcuda.so.1` and `libnvcuvid.so.1`, load here. No
/// context is made and no device is asked for.
pub(crate) fn libraries_load() -> bool {
    let what = "an NVDEC library couldn't be loaded";
    load(CUDA_LIBRARY, what).is_ok() && load(CUVID_LIBRARY, what).is_ok()
}

impl Nvdec {
    /// Loads NVIDIA's driver for a decoder on the CUDA device numbered `device` from 0; one past the
    /// last gives [`Error::NoDevice`].
    pub(crate) fn open(device: u32) -> Result<Self, Error> {
        let library = load(CUVID_LIBRARY, "libnvcuvid.so.1 couldn't be loaded")?;
        let context = Context::on(device)?;
        Ok(Self {
            cuvid: Cuvid::load(&library)?,
            name: context.name()?,
            context: context.keeping(CUVID_LIBRARY, library),
            decoder: ptr::null_mut(),
            output: [0; 2],
            sample_bytes: 1,
            surfaces: 0,
            pool: None,
        })
    }

    /// The device's name.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The size it puts pictures out at, once created.
    pub(crate) fn output(&self) -> [u32; 2] {
        self.output
    }

    /// What NVDEC decodes of `codec` (a `cudaVideoCodec`) in 4:2:0 at `bit_depth`, or None if
    /// nothing.
    pub(crate) fn caps(&self, codec: u32, bit_depth: u8) -> Result<Option<Caps>, Error> {
        let _current = self.context.make_current()?;
        let mut caps = cuvid::DecodeCaps {
            codec_type: codec,
            chroma_format: cuvid::CHROMA_420,
            bit_depth_minus8: u32::from(bit_depth.saturating_sub(8)),
            reserved1: [0; 3],
            is_supported: 0,
            num_nvdecs: 0,
            output_format_mask: 0,
            max_width: 0,
            max_height: 0,
            max_mb_count: 0,
            min_width: 0,
            min_height: 0,
            histogram: [0; 4],
            reserved3: [0; 10],
        };
        // SAFETY: a live CUVIDDECODECAPS with its inputs set, which the driver fills in, with
        // this decoder's context current.
        cuda_ok(
            unsafe { (self.cuvid.get_caps)(&mut caps) },
            "cuvidGetDecoderCaps",
        )?;
        if caps.is_supported == 0 {
            return Ok(None);
        }
        let format = if bit_depth > 8 {
            cuvid::SURFACE_P016
        } else {
            cuvid::SURFACE_NV12
        };
        Ok(Some(Caps {
            min: [caps.min_width, caps.min_height].map(u32::from),
            max: [caps.max_width, caps.max_height],
            max_macroblocks: caps.max_mb_count,
            output: caps.output_format_mask & (1 << format) != 0,
        }))
    }

    /// Creates the decoder: `surfaces` surfaces of `size` (even) for `codec` at `bit_depth`,
    /// put out as NV12 or P016 at the same size, or on the GPU as `target` says.
    pub(crate) fn create(
        &mut self,
        codec: u32,
        bit_depth: u8,
        (size, surfaces): ([u32; 2], u8),
        target: Option<(Target, &Limits)>,
    ) -> Result<(), Error> {
        if !self.decoder.is_null() || size.iter().any(|s| s % 2 != 0) {
            return Err(Error::Driver("a decoder created twice or at an odd size"));
        }
        let output = target.map_or(size, |(t, _)| t.size);
        let shown = target.map_or(size, |(t, _)| t.shown);
        let ten_bit = bit_depth > 8;
        if let Some((target, limits)) = target {
            let shape = Shape {
                size: target.size,
                ten_bit: target.ten_bit,
            };
            self.pool = Some(Pool::new(&self.context, shape, limits)?);
        }
        let [width, height] = size.map(u64::from);
        let [target_width, target_height] = output.map(u64::from);
        let mut info = cuvid::DecodeCreateInfo {
            width,
            height,
            num_decode_surfaces: u64::from(surfaces),
            codec_type: codec,
            chroma_format: cuvid::CHROMA_420,
            creation_flags: cuvid::CREATE_PREFER_CUVID,
            bit_depth_minus8: u64::from(bit_depth.saturating_sub(8)),
            intra_decode_only: 0,
            max_width: width,
            max_height: height,
            reserved1: 0,
            display_area: area(shown, size)?,
            output_format: if ten_bit {
                cuvid::SURFACE_P016
            } else {
                cuvid::SURFACE_NV12
            },
            deinterlace_mode: cuvid::DEINTERLACE_WEAVE,
            target_width,
            target_height,
            num_output_surfaces: 1,
            vid_lock: ptr::null_mut(),
            target_rect: cuvid::Rect::default(),
            enable_histogram: 0,
            reserved2: [0; 4],
        };
        let _current = self.context.make_current()?;
        let mut decoder = ptr::null_mut();
        // SAFETY: a live CUVIDDECODECREATEINFO with every reserved field zero, the handle
        // written to a live local, with this decoder's context current.
        let code = unsafe { (self.cuvid.create)(&mut decoder, &mut info) };
        // A decoder that failed partway must still be destroyed.
        self.decoder = decoder;
        cuda_ok(code, "cuvidCreateDecoder")?;
        if decoder.is_null() {
            return Err(Error::Driver("cuvidCreateDecoder gave no decoder"));
        }
        self.output = output;
        self.sample_bytes = if ten_bit { 2 } else { 1 };
        self.surfaces = surfaces;
        Ok(())
    }

    /// Hands one picture to the decoder, which decodes it while the caller goes on.
    pub(crate) fn decode(&mut self, picture: &Submission<'_>) -> Result<(), Error> {
        let length = picture.bitstream.len();
        let inside = match picture.codec {
            Params::Av1(_) => tiles_inside(picture.offsets, picture.slices, length),
            Params::Vc1(_) | Params::Vp9(_) => {
                starts_inside(picture.offsets, picture.slices, length)
            }
        };
        if self.decoder.is_null() || picture.slot >= self.surfaces || !inside {
            return Err(Error::Driver("a picture outside the decoder or its data"));
        }
        let length = u32::try_from(picture.bitstream.len())
            .map_err(|_| Error::Driver("a picture's data past 4 GiB"))?;
        let mut codec = CodecSpecific {
            reserved: [0; 1024],
        };
        match &picture.codec {
            Params::Av1(av1) => codec.av1 = **av1,
            Params::Vc1(vc1) => codec.vc1 = *vc1,
            Params::Vp9(vp9) => codec.vp9 = **vp9,
        }
        let [w, h] = picture
            .macroblocks
            .map(|m| i32::try_from(m).unwrap_or(i32::MAX));
        let mut params = PicParams {
            pic_width_in_mbs: w,
            frame_height_in_mbs: h,
            curr_pic_idx: i32::from(picture.slot),
            field_pic_flag: 0,
            bottom_field_flag: 0,
            second_field: 0,
            bitstream_data_len: length,
            bitstream_data: picture.bitstream.as_ptr(),
            num_slices: picture.slices,
            slice_data_offsets: picture.offsets.as_ptr(),
            ref_pic_flag: i32::from(picture.reference),
            intra_pic_flag: i32::from(picture.intra),
            reserved: [0; 30],
            codec_specific: codec,
        };
        let _current = self.context.make_current()?;
        // SAFETY: a created decoder and a live CUVIDPICPARAMS whose bitstream pointer and length
        // are a live slice's, and whose offsets are inside it, `slices` pairs (AV1) or
        // `slices` single offsets (VC-1, VP9), both living until
        // the call returns, which reads the data before it does; the surface index is below the
        // decoder's surfaces.
        cuda_ok(
            unsafe { (self.cuvid.decode)(self.decoder, &mut params) },
            "cuvidDecodePicture",
        )
    }

    /// The status of the last decode into `slot`, or None where the driver doesn't report one
    /// for this codec.
    pub(crate) fn status(&self, slot: u8) -> Result<Option<u32>, Error> {
        if self.decoder.is_null() || slot >= self.surfaces {
            return Err(Error::Driver("a status asked of no surface"));
        }
        let mut status = cuvid::DecodeStatus {
            decode_status: 0,
            reserved: [0; 31],
            p_reserved: [0; 8],
        };
        let _current = self.context.make_current()?;
        // SAFETY: a created decoder, a surface index below its surfaces, and a live structure
        // for the answer.
        let code = unsafe { (self.cuvid.status)(self.decoder, i32::from(slot), &mut status) };
        if code == cuda::ERROR_NOT_SUPPORTED {
            return Ok(None);
        }
        cuda_ok(code, "cuvidGetDecodeStatus")?;
        Ok(Some(status.decode_status))
    }

    /// Copies the picture in `slot`, `size` from its top left corner, into `out` as NV12 or
    /// P010 without padding (chroma rounded up for odd sizes), waiting for its decode.
    pub(crate) fn read(
        &mut self,
        slot: u8,
        size: [u32; 2],
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let [w, h] = size.map(|s| s as usize);
        let [sw, sh] = self.output.map(|s| s as usize);
        if self.decoder.is_null() || slot >= self.surfaces || w > sw || h > sh || w == 0 {
            return Err(Error::Driver("a picture read from outside the surfaces"));
        }
        let (luma_row, chroma_row) = (w * self.sample_bytes, w.div_ceil(2) * 2 * self.sample_bytes);
        let chroma_rows = h.div_ceil(2);
        out.clear();
        out.resize(luma_row * h + chroma_row * chroma_rows, 0);
        let _current = self.context.make_current()?;
        let (device, pitch) = self.map(slot)?;
        let copied = self.copy(device, pitch, [luma_row, chroma_row], [h, chroma_rows], out);
        self.unmap(device, copied)
    }

    /// The picture in `slot` as a [`GpuPicture`], waiting for its decode: only from a decoder created
    /// with a [`Target`].
    pub(crate) fn lend(&mut self, slot: u8) -> Result<GpuPicture, Error> {
        let pool = self.pool.as_ref().ok_or(Error::Driver(
            "a picture kept on the GPU by a decoder that reads out",
        ))?;
        if self.decoder.is_null() || slot >= self.surfaces {
            return Err(Error::Driver("a picture taken from outside the surfaces"));
        }
        let row = self.output[0] as usize * self.sample_bytes;
        let narrows = self.sample_bytes == 2 && !pool.shape().ten_bit;
        let mut picture = pool.take()?;
        let _current = self.context.make_current()?;
        let (device, pitch) = self.map(slot)?;
        let copied = if device == 0 || !(row..=MAX_PITCH).contains(&pitch) {
            Err(NO_SURFACE)
        } else {
            // SAFETY: the surface mapped, put out at the pool's size (`create`), and at its bit depth
            // unless `narrows`: its luma rows then half as many of chroma, `pitch` bytes apart. NVDEC writes it again only once it's
            // unmapped, after the wait below.
            let queued = unsafe {
                match narrows {
                    true => picture.narrow_from(device, pitch),
                    false => picture.copy_from(device, pitch),
                }
            };
            // Also where that failed: part of it may be on its way.
            let done = self.context.wait();
            queued.and(done)
        };
        self.unmap(device, copied)?;
        Ok(picture)
    }

    /// Maps the picture in `slot`, a surface of the decoder's, with the context current: its address and
    /// row pitch, both to be checked.
    fn map(&self, slot: u8) -> Result<(u64, usize), Error> {
        let mut params = cuvid::ProcParams {
            progressive_frame: 1,
            second_field: 0,
            top_field_first: 0,
            unpaired_field: 0,
            rest: [0; 31],
        };
        let (mut device, mut pitch) = (0_u64, 0_u32);
        // SAFETY: a created decoder, a surface index below its surfaces, and live locals for
        // the address, pitch and processing parameters (progressive, no raw input).
        let code = unsafe {
            (self.cuvid.map)(
                self.decoder,
                i32::from(slot),
                &mut device,
                &mut pitch,
                &mut params,
            )
        };
        cuda_ok(code, "cuvidMapVideoFrame64")?;
        Ok((device, pitch as usize))
    }

    /// Unmaps the surface [`Self::map`] gave the address of, once, and gives `copied`'s failure first.
    fn unmap(&self, device: u64, copied: Result<(), Error>) -> Result<(), Error> {
        // SAFETY: a surface of this decoder mapped by the caller, which doesn't use it any more, with
        // the context current.
        let code = unsafe { (self.cuvid.unmap)(self.decoder, device) };
        copied?;
        cuda_ok(code, "cuvidUnmapVideoFrame64")
    }

    /// Copies `rows` rows of `row` bytes of a mapped surface's luma, then chroma, planes into
    /// `out`, which holds exactly that.
    fn copy(
        &self,
        device: u64,
        pitch: usize,
        row: [usize; 2],
        rows: [usize; 2],
        out: &mut [u8],
    ) -> Result<(), Error> {
        let surface_rows = self.output[1] as usize;
        if device == 0 || pitch < row[0].max(row[1]) || pitch > MAX_PITCH {
            return Err(NO_SURFACE);
        }
        let luma_bytes = row[0] * rows[0];
        let planes = [
            (0, row[0], rows[0], 0),
            (surface_rows, row[1], rows[1], luma_bytes),
        ];
        for (src_y, width, height, at) in planes {
            let dst = out
                .get_mut(at..at + width * height)
                .ok_or(Error::Driver("a plane outside its picture"))?;
            let copy = cuda::Memcpy2D {
                src_x_in_bytes: 0,
                src_y,
                src_memory_type: cuda::MEMORYTYPE_DEVICE,
                src_host: ptr::null(),
                src_device: device,
                src_array: ptr::null_mut(),
                src_pitch: pitch,
                dst_x_in_bytes: 0,
                dst_y: 0,
                dst_memory_type: cuda::MEMORYTYPE_HOST,
                dst_host: dst.as_mut_ptr().cast(),
                dst_device: 0,
                dst_array: ptr::null_mut(),
                dst_pitch: width,
                width_in_bytes: width,
                height,
            };
            // SAFETY: the source is the mapped surface: `height` rows of `width` bytes from row
            // `src_y`, within its luma plane of `surface_rows` rows or the chroma plane of half
            // that after it, each row inside its pitch; the destination is `dst`, exactly
            // `width` x `height` bytes, live and not otherwise borrowed during the copy.
            let code = unsafe { (self.context.cuda().memcpy_2d)(&copy) };
            cuda_ok(code, "cuMemcpy2D")?;
        }
        Ok(())
    }
}

/// The `display_area` for `shown` of surfaces of `size`: all zero, which means all, unless it's less.
fn area(shown: [u32; 2], size: [u32; 2]) -> Result<cuvid::Rect, Error> {
    if shown == size {
        return Ok(cuvid::Rect::default());
    }
    let inside = shown.iter().zip(size).all(|(&s, of)| s > 0 && s <= of);
    match shown.map(i16::try_from) {
        [Ok(right), Ok(bottom)] if inside => Ok(cuvid::Rect {
            left: 0,
            top: 0,
            right,
            bottom,
        }),
        _ => Err(Error::Driver("a picture shown from outside its surface")),
    }
}

impl Drop for Nvdec {
    fn drop(&mut self) {
        if !self.decoder.is_null()
            && let Ok(_current) = self.context.make_current()
        {
            // SAFETY: the decoder this made, destroyed once, with its context current; the
            // status is ignored, as nothing more can be done.
            unsafe { (self.cuvid.destroy)(self.decoder) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::area;

    #[test]
    fn what_is_shown_is_the_whole_surface_or_less() {
        let of = |shown, size| area(shown, size).map(|r| [r.left, r.top, r.right, r.bottom]);
        assert_eq!(of([1920, 818], [1920, 818]), Ok([0; 4]));
        assert_eq!(of([254, 142], [256, 144]), Ok([0, 0, 254, 142]));
        assert!(of([258, 144], [256, 144]).is_err());
        assert!(of([0, 144], [256, 144]).is_err());
        assert!(of([40_000, 144], [50_000, 144]).is_err());
    }
}
