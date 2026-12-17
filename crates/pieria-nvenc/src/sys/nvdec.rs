//! Decoding through NVDEC: [`Nvdec`] loads `libcuda.so.1` and `libnvcuvid.so.1`, makes a CUDA
//! context, asks what the GPU decodes, creates a decoder, decodes pictures into its surfaces and
//! copies surfaces out to host memory. Every value the driver hands back is checked before it is
//! used: the decoder handle, each mapped surface's address and row pitch, and every status.
//! Everything is freed by `Drop`, on every path: a mapped surface is unmapped before its call
//! returns, then the decoder is destroyed with its context current, then the context.

use std::ffi::{CStr, c_char, c_void};
use std::ptr;

use libloading::Library;

use super::load::{Cuda, Cuvid, load};
use super::{Current, create_context, cuda_ok};
use crate::Error;
use crate::ffi::cuda;
use crate::ffi::cuvid::{self, Av1PicParams, CodecSpecific, PicParams, Vc1PicParams, Vp9PicParams};
use crate::nvdec::{starts_inside, tiles_inside};

const CUDA_LIBRARY: &str = "libcuda.so.1";
const CUVID_LIBRARY: &str = "libnvcuvid.so.1";
/// The widest row pitch taken from `cuvidMapVideoFrame64`, beyond any 8,192-sample row's at
/// two bytes a sample.
const MAX_PITCH: usize = 1 << 16;
/// Room for the device's name; CUDA's are well under this.
const NAME_BYTES: usize = 256;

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

/// An NVDEC decoder on one CUDA device.
pub(crate) struct Nvdec {
    cuda: Cuda,
    cuvid: Cuvid,
    context: *mut c_void,
    decoder: *mut c_void,
    name: String,
    /// The surfaces' width and height, and bytes per sample, once the decoder is created.
    surface: [u32; 2],
    sample_bytes: usize,
    surfaces: u8,
    // Dropped after `drop` has freed what was made through them.
    _cuvid_library: Library,
    _cuda_library: Library,
}

/// Whether NVIDIA's libraries for NVDEC, `libcuda.so.1` and `libnvcuvid.so.1`, load here. No
/// context is made and no device is asked for.
pub(crate) fn libraries_load() -> bool {
    let what = "an NVDEC library couldn't be loaded";
    load(CUDA_LIBRARY, what).is_ok() && load(CUVID_LIBRARY, what).is_ok()
}

impl Nvdec {
    /// Loads NVIDIA's driver and makes a CUDA context on the device numbered `device` from 0, in
    /// CUDA's order; one past the last gives [`Error::NoDevice`].
    pub(crate) fn open(device: u32) -> Result<Self, Error> {
        let cuda_library = load(CUDA_LIBRARY, "libcuda.so.1 couldn't be loaded")?;
        let cuvid_library = load(CUVID_LIBRARY, "libnvcuvid.so.1 couldn't be loaded")?;
        let mut nvdec = Self {
            cuda: Cuda::load(&cuda_library)?,
            cuvid: Cuvid::load(&cuvid_library)?,
            context: ptr::null_mut(),
            decoder: ptr::null_mut(),
            name: String::new(),
            surface: [0; 2],
            sample_bytes: 1,
            surfaces: 0,
            _cuvid_library: cuvid_library,
            _cuda_library: cuda_library,
        };
        let handle = create_context(&nvdec.cuda, device, &mut nvdec.context)?;
        let mut name = [0 as c_char; NAME_BYTES];
        // SAFETY: the driver writes at most `NAME_BYTES` bytes, NUL included, into the live
        // local; `handle` came from cuDeviceGet.
        let code = unsafe { (nvdec.cuda.device_get_name)(name.as_mut_ptr(), 256, handle) };
        cuda_ok(code, "cuDeviceGetName")?;
        let bytes: Vec<u8> = name.iter().map(|&c| c as u8).collect();
        nvdec.name = CStr::from_bytes_until_nul(&bytes)
            .map_err(|_| Error::Driver("cuDeviceGetName gave no ending"))?
            .to_string_lossy()
            .into_owned();
        Ok(nvdec)
    }

    /// The device's name.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Makes the context current on this thread until the guard is dropped.
    fn make_current(&self) -> Result<Current, Error> {
        // SAFETY: the context `open` made and nothing has destroyed; pushing it only changes
        // which context this thread's CUDA calls use, until the guard pops it.
        cuda_ok(
            unsafe { (self.cuda.ctx_push)(self.context) },
            "cuCtxPushCurrent",
        )?;
        Ok(Current(self.cuda.ctx_pop))
    }

    /// What NVDEC decodes of `codec` (a `cudaVideoCodec`) in 4:2:0 at `bit_depth`, or None if
    /// nothing.
    pub(crate) fn caps(&self, codec: u32, bit_depth: u8) -> Result<Option<Caps>, Error> {
        let _current = self.make_current()?;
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
    /// put out as NV12 or P016 at the same size.
    pub(crate) fn create(
        &mut self,
        codec: u32,
        bit_depth: u8,
        size: [u32; 2],
        surfaces: u8,
    ) -> Result<(), Error> {
        if !self.decoder.is_null() || size.iter().any(|s| s % 2 != 0) {
            return Err(Error::Driver("a decoder created twice or at an odd size"));
        }
        let [width, height] = size.map(u64::from);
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
            display_area: cuvid::Rect::default(),
            output_format: if bit_depth > 8 {
                cuvid::SURFACE_P016
            } else {
                cuvid::SURFACE_NV12
            },
            deinterlace_mode: cuvid::DEINTERLACE_WEAVE,
            target_width: width,
            target_height: height,
            num_output_surfaces: 1,
            vid_lock: ptr::null_mut(),
            target_rect: cuvid::Rect::default(),
            enable_histogram: 0,
            reserved2: [0; 4],
        };
        let _current = self.make_current()?;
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
        self.surface = size;
        self.sample_bytes = if bit_depth > 8 { 2 } else { 1 };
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
        let _current = self.make_current()?;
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
        let _current = self.make_current()?;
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
        let [sw, sh] = self.surface.map(|s| s as usize);
        if self.decoder.is_null() || slot >= self.surfaces || w > sw || h > sh || w == 0 {
            return Err(Error::Driver("a picture read from outside the surfaces"));
        }
        let (luma_row, chroma_row) = (w * self.sample_bytes, w.div_ceil(2) * 2 * self.sample_bytes);
        let chroma_rows = h.div_ceil(2);
        out.clear();
        out.resize(luma_row * h + chroma_row * chroma_rows, 0);
        let _current = self.make_current()?;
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
        let copied = self.copy(
            device,
            pitch as usize,
            [luma_row, chroma_row],
            [h, chroma_rows],
            out,
        );
        // SAFETY: unmaps the surface mapped above, once.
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
        let surface_rows = self.surface[1] as usize;
        if device == 0 || pitch < row[0].max(row[1]) || pitch > MAX_PITCH {
            return Err(Error::Driver(
                "cuvidMapVideoFrame64 gave no surface or a pitch out of bounds",
            ));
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
            cuda_ok(unsafe { (self.cuda.memcpy_2d)(&copy) }, "cuMemcpy2D")?;
        }
        Ok(())
    }
}

impl Drop for Nvdec {
    fn drop(&mut self) {
        if !self.decoder.is_null()
            && let Ok(_current) = self.make_current()
        {
            // SAFETY: the decoder this made, destroyed once, with its context current; the
            // status is ignored, as nothing more can be done.
            unsafe { (self.cuvid.destroy)(self.decoder) };
        }
        if !self.context.is_null() {
            // SAFETY: the context `open` made, destroyed once, after the decoder.
            unsafe { (self.cuda.ctx_destroy)(self.context) };
        }
    }
}
