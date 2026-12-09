//! Encoding pictures through an open session: [`Hardware`] for [`Nvidia`].

use std::ptr;

use super::{Nvidia, Slot, cuda_ok, nvenc_ok};
use crate::Error;
use crate::encoder::{Hardware, Submitted};
use crate::ffi::{self, cuda};

impl Nvidia {
    fn slot(&self, slot: usize) -> Result<&Slot, Error> {
        self.slots
            .get(slot)
            .ok_or(Error::Settings("a slot past the session's"))
    }
}

impl Hardware for Nvidia {
    fn parameter_sets(&self) -> &[u8] {
        Nvidia::parameter_sets(self)
    }

    fn upload(&mut self, slot: usize, picture: &[u8]) -> Result<(), Error> {
        let rows = self.height as usize * 3 / 2;
        let s = self.slot(slot)?;
        if picture.len() != self.width * rows {
            return Err(Error::Settings("a picture of the wrong size"));
        }
        let copy = cuda::Memcpy2D {
            src_x_in_bytes: 0,
            src_y: 0,
            src_memory_type: cuda::MEMORYTYPE_HOST,
            src_host: picture.as_ptr().cast(),
            src_device: 0,
            src_array: ptr::null_mut(),
            src_pitch: self.width,
            dst_x_in_bytes: 0,
            dst_y: 0,
            dst_memory_type: cuda::MEMORYTYPE_DEVICE,
            dst_host: ptr::null_mut(),
            dst_device: s.device,
            dst_array: ptr::null_mut(),
            dst_pitch: s.pitch,
            width_in_bytes: self.width,
            height: rows,
        };
        // SAFETY: `picture` holds exactly `rows` rows of `width` bytes; the slot's memory holds
        // `rows` rows of `pitch` >= `width` bytes; the copy finishes before the call returns.
        cuda_ok(unsafe { (self.cuda.memcpy_2d)(&copy) }, "cuMemcpy2D")
    }

    fn submit(&mut self, slot: Option<(usize, bool)>) -> Result<Submitted, Error> {
        let mut pic = ffi::PicParams {
            version: ffi::PIC_PARAMS_VER,
            input_width: self.width as u32,
            input_height: self.height,
            input_pitch: 0,
            encode_pic_flags: ffi::PIC_FLAG_EOS,
            frame_idx: 0,
            input_time_stamp: 0,
            input_duration: 0,
            input_buffer: ptr::null_mut(),
            output_bitstream: ptr::null_mut(),
            completion_event: ptr::null_mut(),
            buffer_fmt: ffi::BUFFER_FORMAT_NV12,
            picture_struct: ffi::PIC_STRUCT_FRAME,
            picture_type: 0,
            rest: [0; 410],
        };
        if let Some((slot, idr)) = slot {
            let encoder = self.encoder;
            let map_input = self.nvenc.map;
            let s = self
                .slots
                .get_mut(slot)
                .ok_or(Error::Settings("a slot past the session's"))?;
            let mut map = ffi::MapInputResource {
                version: ffi::MAP_INPUT_RESOURCE_VER,
                sub_resource_index: 0,
                input_resource: ptr::null_mut(),
                registered_resource: s.registered,
                mapped_resource: ptr::null_mut(),
                mapped_buffer_fmt: 0,
                reserved1: [0; 251],
                reserved2: [0; 63],
            };
            // SAFETY: an initialised session and a live, versioned structure naming a resource
            // this session registered and hasn't mapped.
            let status = unsafe { map_input(encoder, &mut map) };
            s.mapped = map.mapped_resource;
            nvenc_ok(status, "nvEncMapInputResource")?;
            if s.mapped.is_null() || map.mapped_buffer_fmt != ffi::BUFFER_FORMAT_NV12 {
                return Err(Error::Driver("a mapped picture that's null or not NV12"));
            }
            pic.input_pitch = s.pitch as u32;
            pic.encode_pic_flags = if idr { ffi::PIC_FLAG_FORCEIDR } else { 0 };
            pic.input_buffer = s.mapped;
            pic.output_bitstream = s.bitstream;
        }
        // SAFETY: an initialised session and a live, versioned structure naming this
        // session's mapped picture and output buffer, or none with the end-of-stream flag.
        match unsafe { (self.nvenc.encode)(self.encoder, &mut pic) } {
            ffi::SUCCESS => Ok(Submitted::Ready),
            ffi::ERR_NEED_MORE_INPUT => Ok(Submitted::NeedMoreInput),
            status => Err(Error::Nvenc {
                call: "nvEncEncodePicture",
                status,
            }),
        }
    }

    fn take(&mut self, slot: usize, out: &mut Vec<u8>, max: usize) -> Result<(), Error> {
        let encoder = self.encoder;
        let nvenc = &self.nvenc;
        let s = self
            .slots
            .get_mut(slot)
            .ok_or(Error::Settings("a slot past the session's"))?;
        let mut lock = ffi::LockBitstream {
            version: ffi::LOCK_BITSTREAM_VER,
            flags: 0,
            output_bitstream: s.bitstream,
            slice_offsets: ptr::null_mut(),
            frame_idx: 0,
            hw_encode_status: 0,
            num_slices: 0,
            bitstream_size_in_bytes: 0,
            output_time_stamp: 0,
            output_duration: 0,
            bitstream_buffer_ptr: ptr::null_mut(),
            picture_type: 0,
            picture_struct: 0,
            rest: [0; 185],
        };
        // SAFETY: an initialised session and a live, versioned structure naming this session's
        // output buffer, submitted and reported encoded.
        nvenc_ok(
            unsafe { (nvenc.lock)(encoder, &mut lock) },
            "nvEncLockBitstream",
        )?;
        let size = lock.bitstream_size_in_bytes as usize;
        let copied = if size > max {
            Err(Error::Driver(
                "a picture larger than H.264 allows at this size",
            ))
        } else if lock.bitstream_buffer_ptr.is_null() {
            Err(Error::Driver("a locked picture at a null address"))
        } else {
            // SAFETY: while locked, the driver's buffer holds `size` bytes of the picture at
            // `bitstream_buffer_ptr`; they're copied out before the unlock below.
            let bytes =
                unsafe { std::slice::from_raw_parts(lock.bitstream_buffer_ptr.cast::<u8>(), size) };
            out.extend_from_slice(bytes);
            Ok(())
        };
        // SAFETY: the buffer was locked above; nothing refers to its memory after this.
        let unlocked = unsafe { (nvenc.unlock)(encoder, s.bitstream) };
        // SAFETY: the picture was mapped when submitted, and its encoding has been read.
        let unmapped = unsafe { (nvenc.unmap)(encoder, s.mapped) };
        s.mapped = ptr::null_mut();
        copied?;
        nvenc_ok(unlocked, "nvEncUnlockBitstream")?;
        nvenc_ok(unmapped, "nvEncUnmapInputResource")
    }
}
