//! Encoding pictures through an open session. [`Session`] gives the encoding loop its
//! [`Hardware`]; it's crate-private, so only the loop, which calls in the order NVIDIA's driver
//! needs, can drive a session: the driver crashes when a picture is read too early.

use std::ffi::c_void;
use std::ptr;

use super::picture::{GpuPicture, Shape};
use super::{Nvidia, Slot, cuda_ok, nvenc_ok};
use crate::Error;
use crate::encoder::{Hardware, Submitted};
use crate::ffi::{self, cuda};

/// An [`Nvidia`] session as the encoding loop drives it.
pub(crate) struct Session(pub(crate) Nvidia);

impl Hardware for Session {
    fn parameter_sets(&self) -> &[u8] {
        self.0.parameter_sets()
    }

    fn upload(&mut self, slot: usize, picture: &[u8]) -> Result<(), Error> {
        let _current = self.0.context.make_current()?;
        self.0.upload(slot, picture)
    }

    fn copy(&mut self, slot: usize, picture: &GpuPicture) -> Result<(), Error> {
        self.0.copy(slot, picture)
    }

    fn submit(&mut self, slot: Option<(usize, bool)>) -> Result<Submitted, Error> {
        let _current = self.0.context.make_current()?;
        self.0.submit(slot)
    }

    /// Reads `slot`'s encoded picture into `out` and frees the slot, with the context current.
    fn take(&mut self, slot: usize, out: &mut Vec<u8>, max: usize) -> Result<(), Error> {
        let _current = self.0.context.make_current()?;
        self.0.take(slot, out, max)
    }
}

/// `NV_ENC_LOCK_BITSTREAM` for `bitstream`, to be filled in.
fn lock_params(bitstream: *mut c_void) -> ffi::LockBitstream {
    ffi::LockBitstream {
        version: ffi::LOCK_BITSTREAM_VER,
        flags: 0,
        output_bitstream: bitstream,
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
    }
}

impl Nvidia {
    fn slot(&self, slot: usize) -> Result<&Slot, Error> {
        self.slots
            .get(slot)
            .ok_or(Error::Settings("a slot past the session's"))
    }

    /// Before teardown, ends the stream if the driver still holds pictures, and waits for each
    /// in the order it took them, as NVENC's header asks before resources are freed. Statuses
    /// are ignored: nothing more can be done.
    pub(super) fn flush(&self) {
        let mut queued: Vec<(u64, *mut c_void)> = self
            .slots
            .iter()
            .filter_map(|s| s.queued.map(|order| (order, s.bitstream)))
            .collect();
        if queued.is_empty() {
            return;
        }
        let mut end = self.picture_params();
        // SAFETY: an initialised session and a live, versioned structure with only the
        // end-of-stream flag, naming no picture or buffer.
        if unsafe { (self.nvenc.encode)(self.encoder, &mut end) } != ffi::SUCCESS {
            return;
        }
        queued.sort_unstable_by_key(|&(order, _)| order);
        for (_, bitstream) in queued {
            let mut lock = lock_params(bitstream);
            // SAFETY: an output buffer the driver took a picture for, every picture of which is
            // ready after the end of the stream; locked and unlocked in the order submitted.
            unsafe {
                if (self.nvenc.lock)(self.encoder, &mut lock) == ffi::SUCCESS {
                    (self.nvenc.unlock)(self.encoder, bitstream);
                }
            }
        }
    }

    /// `NV_ENC_PIC_PARAMS` for the end of the stream, to be filled in for a picture.
    fn picture_params(&self) -> ffi::PicParams {
        ffi::PicParams {
            version: ffi::PIC_PARAMS_VER,
            input_width: self.width,
            input_height: self.height,
            input_pitch: 0,
            encode_pic_flags: ffi::PIC_FLAG_EOS,
            frame_idx: 0,
            input_time_stamp: 0,
            input_duration: 0,
            input_buffer: ptr::null_mut(),
            output_bitstream: ptr::null_mut(),
            completion_event: ptr::null_mut(),
            buffer_fmt: self.codec.buffer_format(),
            picture_struct: ffi::PIC_STRUCT_FRAME,
            picture_type: 0,
            rest: [0; 410],
        }
    }

    /// Copies an NV12 or P010 picture into `slot`'s CUDA memory, with the context current.
    fn upload(&mut self, slot: usize, picture: &[u8]) -> Result<(), Error> {
        let rows = self.height as usize * 3 / 2;
        let s = self.slot(slot)?;
        if picture.len() != self.row_bytes * rows {
            return Err(Error::Settings("a picture of the wrong size"));
        }
        let copy = cuda::Memcpy2D {
            src_x_in_bytes: 0,
            src_y: 0,
            src_memory_type: cuda::MEMORYTYPE_HOST,
            src_host: picture.as_ptr().cast(),
            src_device: 0,
            src_array: ptr::null_mut(),
            src_pitch: self.row_bytes,
            dst_x_in_bytes: 0,
            dst_y: 0,
            dst_memory_type: cuda::MEMORYTYPE_DEVICE,
            dst_host: ptr::null_mut(),
            dst_device: s.device,
            dst_array: ptr::null_mut(),
            dst_pitch: s.pitch,
            width_in_bytes: self.row_bytes,
            height: rows,
        };
        // SAFETY: the session's context is current (`Session`); `picture` holds exactly `rows`
        // rows of `row_bytes` bytes and the slot's memory `rows` rows of `pitch` >= `row_bytes`
        // bytes.
        // From pageable memory the call returns once `picture` is staged, which may be before
        // the copy reaches the GPU; NVENC reads the slot on the same default stream, after it.
        cuda_ok(
            unsafe { (self.context.cuda().memcpy_2d)(&copy) },
            "cuMemcpy2D",
        )
    }

    /// Copies a picture decoded on the same device into `slot`'s CUDA memory, on the GPU.
    fn copy(&mut self, slot: usize, picture: &GpuPicture) -> Result<(), Error> {
        let shape = Shape {
            size: [self.width, self.height],
            ten_bit: self.codec.ten_bit(),
        };
        if picture.shape() != shape || !picture.is_in(&self.context) {
            return Err(Error::Settings(
                "a picture on the GPU of another size, depth or device",
            ));
        }
        let s = self.slot(slot)?;
        // SAFETY: the slot's memory was allocated in this context for pictures of `shape`, its rows
        // `pitch` bytes apart. The slot is free, so nothing else writes it, and NVENC reads it on the
        // same default stream, after the copy.
        unsafe { picture.copy_to(s.device, s.pitch) }
    }

    /// Submits `slot`'s picture, or the end of the stream, with the context current.
    fn submit(&mut self, slot: Option<(usize, bool)>) -> Result<Submitted, Error> {
        let mut pic = self.picture_params();
        if let Some((slot, idr)) = slot {
            let encoder = self.encoder;
            let map_input = self.nvenc.map;
            let format = self.codec.buffer_format();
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
            if s.mapped.is_null() || map.mapped_buffer_fmt != format {
                return Err(Error::Driver(
                    "a mapped picture that's null or not in the format registered",
                ));
            }
            pic.input_pitch = s.pitch as u32;
            pic.encode_pic_flags = if idr { ffi::PIC_FLAG_FORCEIDR } else { 0 };
            pic.input_buffer = s.mapped;
            pic.output_bitstream = s.bitstream;
        }
        // SAFETY: an initialised session and a live, versioned structure naming this
        // session's mapped picture and output buffer, or none with the end-of-stream flag.
        let submitted = match unsafe { (self.nvenc.encode)(self.encoder, &mut pic) } {
            ffi::SUCCESS => Submitted::Ready,
            ffi::ERR_NEED_MORE_INPUT => Submitted::NeedMoreInput,
            status => {
                return Err(Error::Nvenc {
                    call: "nvEncEncodePicture",
                    status,
                });
            }
        };
        if let Some(s) = slot.and_then(|(slot, _)| self.slots.get_mut(slot)) {
            s.queued = Some(self.submissions);
            self.submissions += 1;
        }
        Ok(submitted)
    }

    /// Reads `slot`'s encoded picture into `out` and frees the slot, with the context current.
    fn take(&mut self, slot: usize, out: &mut Vec<u8>, max: usize) -> Result<(), Error> {
        let encoder = self.encoder;
        let nvenc = &self.nvenc;
        let s = self
            .slots
            .get_mut(slot)
            .ok_or(Error::Settings("a slot past the session's"))?;
        let mut lock = lock_params(s.bitstream);
        // SAFETY: an initialised session and a live, versioned structure naming this session's
        // output buffer, submitted and reported encoded.
        nvenc_ok(
            unsafe { (nvenc.lock)(encoder, &mut lock) },
            "nvEncLockBitstream",
        )?;
        let size = lock.bitstream_size_in_bytes as usize;
        let copied = if size > max {
            Err(Error::Driver(
                "a picture larger than the codec allows at this size",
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
        s.queued = None;
        copied?;
        nvenc_ok(unlocked, "nvEncUnlockBitstream")?;
        nvenc_ok(unmapped, "nvEncUnmapInputResource")
    }
}
