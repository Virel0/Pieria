//! The only code that calls NVIDIA's libraries, behind [`Nvidia`]'s safe methods and those of
//! NVDEC's decoder (`nvdec`). The libraries are loaded at run time by their standard names, so
//! a machine without NVIDIA's driver gets [`Error::NoDriver`] rather than failing to start. Each `unsafe` block says what makes its
//! call sound. Every value the driver hands back is checked before it's used: handles for
//! null, the row pitch and each picture's size against bounds, and statuses for success.
//!
//! Everything made through the driver is freed by [`Nvidia`]'s `Drop`, on every path: NVENC's
//! resources, then its session, then the CUDA memory it read, then the CUDA context, and the
//! libraries last. The session's CUDA context is made current only around Pieria's own calls
//! and taken off again after them, so another session on the same thread, or a host's own
//! context, is left as it was. Raw pointers keep [`Nvidia`] on the thread that opened it.

use std::ffi::c_void;
use std::ptr;

use libloading::Library;

use load::{Cuda, Nvenc, load};
use pieria_core::Limits;

use crate::ffi::{self, cuda};
use crate::settings::{self, Settings};
use crate::{Codec, Error};

mod encode;
mod load;
mod nvdec;

pub(crate) use encode::Session;
pub(crate) use nvdec::{Nvdec, Params, Submission, libraries_load};

const CUDA_LIBRARY: &str = "libcuda.so.1";
const NVENC_LIBRARY: &str = "libnvidia-encode.so.1";
/// Bytes offered for the parameter sets; the header's `NV_MAX_SEQ_HDR_LEN` is 512.
const PARAMETER_SETS_CAPACITY: u32 = 1024;
/// The widest row pitch taken from `cuMemAllocPitch`, beyond any 8,192-sample row of P010's.
const MAX_PITCH: usize = 1 << 16;
/// The most codecs read from the driver's list; it lists three.
const MAX_CODECS: usize = 16;

/// One picture's place: its CUDA memory, NVENC's handles for it, and its output buffer.
struct Slot {
    device: cuda::DevicePtr,
    pitch: usize,
    registered: *mut c_void,
    mapped: *mut c_void,
    bitstream: *mut c_void,
    /// When the driver took this slot's picture, counting from 0, until it's read.
    queued: Option<u64>,
}

/// An NVENC session on a CUDA device, encoding one [`Codec`].
pub struct Nvidia {
    cuda: Cuda,
    nvenc: Nvenc,
    context: *mut c_void,
    encoder: *mut c_void,
    slots: Vec<Slot>,
    codec: Codec,
    /// The pictures' width, in samples.
    width: u32,
    /// The bytes of each row of a picture: its width, twice that for P010.
    row_bytes: usize,
    height: u32,
    parameter_sets: Vec<u8>,
    /// Pictures the driver has taken.
    submissions: u64,
    // Dropped after `drop` has freed what was made through them.
    _nvenc_library: Library,
    _cuda_library: Library,
}

fn cuda_ok(code: u32, call: &'static str) -> Result<(), Error> {
    match code {
        cuda::SUCCESS => Ok(()),
        cuda::ERROR_NO_DEVICE => Err(Error::NoDevice),
        code => Err(Error::Cuda { call, code }),
    }
}

fn nvenc_ok(status: u32, call: &'static str) -> Result<(), Error> {
    match status {
        ffi::SUCCESS => Ok(()),
        status => Err(Error::Nvenc { call, status }),
    }
}

/// Creates a CUDA context on the device numbered `ordinal`, and gives the device. The context
/// is written to `context` as soon as the driver gives one, so the caller destroys it even when
/// a later check fails; it's left current on no thread.
fn create_context(cuda: &Cuda, ordinal: u32, context: &mut *mut c_void) -> Result<i32, Error> {
    // SAFETY: cuInit takes flags, which must be 0.
    cuda_ok(unsafe { (cuda.init)(0) }, "cuInit")?;
    let mut count = 0;
    // SAFETY: writes one int through a pointer to a live local.
    let code = unsafe { (cuda.device_get_count)(&mut count) };
    cuda_ok(code, "cuDeviceGetCount")?;
    let ordinal = i32::try_from(ordinal).map_err(|_| Error::NoDevice)?;
    if ordinal >= count {
        return Err(Error::NoDevice);
    }
    let mut device = 0;
    // SAFETY: `ordinal` is below the count just read; writes one int to a live local.
    cuda_ok(
        unsafe { (cuda.device_get)(&mut device, ordinal) },
        "cuDeviceGet",
    )?;
    let mut created = ptr::null_mut();
    // SAFETY: `device` came from cuDeviceGet; the flag is one the call takes; the context handle
    // is written to a live local.
    let code = unsafe { (cuda.ctx_create)(&mut created, cuda::CTX_SCHED_BLOCKING_SYNC, device) };
    *context = created;
    cuda_ok(code, "cuCtxCreate")?;
    if created.is_null() {
        return Err(Error::Driver("cuCtxCreate gave no context"));
    }
    // cuCtxCreate leaves the new context current; take it off so the thread's own is back.
    drop(Current(cuda.ctx_pop));
    Ok(device)
}

impl Nvidia {
    /// The stream's sequence and picture parameter sets, as Annex B.
    pub fn parameter_sets(&self) -> &[u8] {
        &self.parameter_sets
    }

    /// Loads NVIDIA's driver, opens an NVENC session for `settings` in H.264 on the first CUDA
    /// device, and makes room for [`Settings::slots`] pictures.
    pub fn open(settings: &Settings, limits: &Limits) -> Result<Self, Error> {
        Self::open_on(0, settings, limits)
    }

    /// As [`Nvidia::open`], on the CUDA device numbered `device` from 0 in the driver's order;
    /// one past the last gives [`Error::NoDevice`].
    pub fn open_on(device: u32, settings: &Settings, limits: &Limits) -> Result<Self, Error> {
        Self::open_codec_on(device, Codec::H264, settings, limits)
    }

    /// As [`Nvidia::open_on`], encoding `codec`. A GPU whose NVENC doesn't list the codec gives
    /// [`Error::NoCodec`].
    pub fn open_codec_on(
        device: u32,
        codec: Codec,
        settings: &Settings,
        limits: &Limits,
    ) -> Result<Self, Error> {
        settings.check_for(codec)?;
        let cuda_library = load(CUDA_LIBRARY, "libcuda.so.1 couldn't be loaded")?;
        let nvenc_library = load(NVENC_LIBRARY, "libnvidia-encode.so.1 couldn't be loaded")?;
        let mut gpu = Self {
            cuda: Cuda::load(&cuda_library)?,
            nvenc: Nvenc::load(&nvenc_library)?,
            context: ptr::null_mut(),
            encoder: ptr::null_mut(),
            slots: Vec::new(),
            codec,
            width: settings.width,
            row_bytes: settings.width as usize * if codec.ten_bit() { 2 } else { 1 },
            height: settings.height,
            parameter_sets: Vec::new(),
            submissions: 0,
            _nvenc_library: nvenc_library,
            _cuda_library: cuda_library,
        };
        create_context(&gpu.cuda, device, &mut gpu.context)?;
        let current = gpu.make_current()?;
        gpu.open_session(settings)?;
        gpu.read_parameter_sets()?;
        for _ in 0..settings.slots() {
            gpu.add_slot(limits)?;
        }
        drop(current);
        Ok(gpu)
    }

    /// Makes the session's CUDA context current on this thread until the guard is dropped.
    fn make_current(&self) -> Result<Current, Error> {
        // SAFETY: the context this session made and hasn't destroyed; pushing it only changes
        // which context this thread's CUDA calls use, until the guard pops it.
        cuda_ok(
            unsafe { (self.cuda.ctx_push)(self.context) },
            "cuCtxPushCurrent",
        )?;
        Ok(Current(self.cuda.ctx_pop))
    }

    fn open_session(&mut self, settings: &Settings) -> Result<(), Error> {
        let mut params = ffi::OpenSessionExParams {
            version: ffi::OPEN_SESSION_EX_VER,
            device_type: ffi::DEVICE_TYPE_CUDA,
            device: self.context,
            reserved: ptr::null_mut(),
            api_version: ffi::API_VERSION,
            reserved1: [0; 253],
            reserved2: [0; 64],
        };
        let mut encoder = ptr::null_mut();
        // SAFETY: `params` is a live, versioned structure naming the CUDA context this session
        // made; the session handle is written to a live local.
        let status = unsafe { (self.nvenc.open_session)(&mut params, &mut encoder) };
        // A session that failed to open must still be destroyed.
        self.encoder = encoder;
        nvenc_ok(status, "nvEncOpenEncodeSessionEx")?;
        if encoder.is_null() {
            return Err(Error::Driver("nvEncOpenEncodeSessionEx gave no session"));
        }
        self.check_codec()?;
        crate::codec::check_sizes(settings, self.sizes()?)?;
        let mut preset = ffi::PresetConfig {
            version: ffi::PRESET_CONFIG_VER,
            preset_cfg: settings::EMPTY_CONFIG,
            reserved1: [0; 255],
            reserved2: [0; 64],
        };
        let (codec, guid, tuning) = (
            self.codec.guid(),
            settings.preset_guid(),
            settings.tuning_value(),
        );
        // SAFETY: an open session, GUIDs and a tuning value from the header, and a live,
        // versioned NV_ENC_PRESET_CONFIG for the driver to fill in.
        let status =
            unsafe { (self.nvenc.preset_config)(encoder, codec, guid, tuning, &mut preset) };
        nvenc_ok(status, "nvEncGetEncodePresetConfigEx")?;
        let mut config = preset.preset_cfg;
        settings::configure_codec(&mut config, settings, self.codec);
        let mut init = settings::initialize_codec_params(settings, self.codec, &mut config);
        // SAFETY: an open session and live, versioned structures; `init` points at `config`,
        // which outlives the call.
        let status = unsafe { (self.nvenc.initialize)(encoder, &mut init) };
        nvenc_ok(status, "nvEncInitializeEncoder")
    }

    /// Checks the session's NVENC lists the codec among those it encodes.
    fn check_codec(&self) -> Result<(), Error> {
        let mut listed = [ffi::Guid::default(); MAX_CODECS];
        let mut count = 0_u32;
        // SAFETY: an open session; the driver writes at most `MAX_CODECS` GUIDs to `listed`,
        // which holds that many, and their number to `count`, both live for the call.
        let status = unsafe {
            (self.nvenc.encode_guids)(
                self.encoder,
                listed.as_mut_ptr(),
                MAX_CODECS as u32,
                &mut count,
            )
        };
        nvenc_ok(status, "nvEncGetEncodeGUIDs")?;
        let listed = listed.get(..count as usize).unwrap_or(&listed);
        if listed.contains(&self.codec.guid()) {
            Ok(())
        } else {
            Err(Error::NoCodec(self.codec.missing()))
        }
    }

    /// The smallest and largest width, then the smallest and largest height, the session's NVENC
    /// encodes in the codec (`NV_ENC_CAPS_WIDTH_MIN` and the rest).
    fn sizes(&self) -> Result<[i32; 4], Error> {
        let mut sizes = [0_i32; 4];
        let asked = [
            ffi::codec::CAPS_WIDTH_MIN,
            ffi::codec::CAPS_WIDTH_MAX,
            ffi::codec::CAPS_HEIGHT_MIN,
            ffi::codec::CAPS_HEIGHT_MAX,
        ];
        for (size, caps_to_query) in sizes.iter_mut().zip(asked) {
            let mut param = ffi::codec::CapsParam {
                version: ffi::codec::CAPS_PARAM_VER,
                caps_to_query,
                reserved: [0; 62],
            };
            // SAFETY: an open session, a codec GUID it lists (`check_codec`), a live, versioned
            // NV_ENC_CAPS_PARAM naming a capability from the header, and one int to write.
            let status = unsafe {
                (self.nvenc.encode_caps)(self.encoder, self.codec.guid(), &mut param, size)
            };
            nvenc_ok(status, "nvEncGetEncodeCaps")?;
        }
        Ok(sizes)
    }

    fn read_parameter_sets(&mut self) -> Result<(), Error> {
        let mut buffer = vec![0_u8; PARAMETER_SETS_CAPACITY as usize];
        let mut size = 0_u32;
        let mut payload = ffi::SequenceParamPayload {
            version: ffi::SEQUENCE_PARAM_PAYLOAD_VER,
            in_buffer_size: PARAMETER_SETS_CAPACITY,
            sps_id: 0,
            pps_id: 0,
            sps_pps_buffer: buffer.as_mut_ptr().cast(),
            out_sps_pps_payload_size: &mut size,
            reserved: [0; 250],
            reserved2: [0; 64],
        };
        // SAFETY: an initialised session; the driver writes at most `in_buffer_size` bytes to
        // `buffer` and the size to `size`, both live for the call.
        let status = unsafe { (self.nvenc.sequence_params)(self.encoder, &mut payload) };
        nvenc_ok(status, "nvEncGetSequenceParams")?;
        if size > PARAMETER_SETS_CAPACITY {
            return Err(Error::Driver("parameter sets longer than the room given"));
        }
        buffer.truncate(size as usize);
        self.parameter_sets = buffer;
        Ok(())
    }

    fn add_slot(&mut self, limits: &Limits) -> Result<(), Error> {
        let rows = self.height as usize * 3 / 2;
        let (mut device, mut pitch) = (0, 0);
        // SAFETY: `open` made the session's context current; the allocation's address and
        // pitch are written to live locals; 16 is an element size the call takes.
        let code = unsafe {
            (self.cuda.mem_alloc_pitch)(&mut device, &mut pitch, self.row_bytes, rows, 16)
        };
        cuda_ok(code, "cuMemAllocPitch")?;
        self.slots.push(Slot {
            device,
            pitch,
            registered: ptr::null_mut(),
            mapped: ptr::null_mut(),
            bitstream: ptr::null_mut(),
            queued: None,
        });
        if device == 0 || !(self.row_bytes..=MAX_PITCH).contains(&pitch) {
            return Err(Error::Driver(
                "cuMemAllocPitch gave no memory or a pitch out of bounds",
            ));
        }
        limits.allocation((pitch * rows) as u64, 0)?;
        let mut register = ffi::RegisterResource {
            version: ffi::REGISTER_RESOURCE_VER,
            resource_type: ffi::RESOURCE_CUDA_DEVICE_PTR,
            width: self.width,
            height: self.height,
            pitch: pitch as u32,
            sub_resource_index: 0,
            resource_to_register: device as *mut c_void,
            registered_resource: ptr::null_mut(),
            buffer_format: self.codec.buffer_format(),
            buffer_usage: ffi::USAGE_INPUT_IMAGE,
            input_fence_point: ptr::null_mut(),
            chroma_offset: [0; 2],
            reserved1: [0; 245],
            reserved2: [0; 61],
        };
        // SAFETY: an initialised session and a live, versioned structure describing CUDA
        // memory of `pitch` x `rows` bytes this session allocated, `pitch` at least a row of
        // `width` samples in the format named.
        let status = unsafe { (self.nvenc.register)(self.encoder, &mut register) };
        let mut bitstream = ffi::CreateBitstreamBuffer {
            version: ffi::CREATE_BITSTREAM_BUFFER_VER,
            size: 0,
            memory_heap: 0,
            reserved: 0,
            bitstream_buffer: ptr::null_mut(),
            bitstream_buffer_ptr: ptr::null_mut(),
            reserved1: [0; 58],
            reserved2: [0; 64],
        };
        let slot = self.slots.last_mut().ok_or(Error::Driver("no slot"))?;
        slot.registered = register.registered_resource;
        nvenc_ok(status, "nvEncRegisterResource")?;
        // SAFETY: an initialised session and a live, versioned structure.
        let status = unsafe { (self.nvenc.create_bitstream)(self.encoder, &mut bitstream) };
        slot.bitstream = bitstream.bitstream_buffer;
        nvenc_ok(status, "nvEncCreateBitstreamBuffer")?;
        if slot.registered.is_null() || slot.bitstream.is_null() {
            return Err(Error::Driver("a null handle for a picture's buffers"));
        }
        Ok(())
    }
}

/// Takes the context [`Nvidia::make_current`] pushed off the thread again when dropped.
struct Current(cuda::CtxPopCurrent);

impl Drop for Current {
    fn drop(&mut self) {
        let mut popped = ptr::null_mut();
        // SAFETY: pops the context pushed when this guard was made, writing its handle to a
        // live local; the status is ignored, as nothing more can be done.
        unsafe { (self.0)(&mut popped) };
    }
}

impl Drop for Nvidia {
    fn drop(&mut self) {
        // CUDA memory is freed only with the session's context current; without it, destroying
        // the context frees the memory instead.
        let current = if self.context.is_null() {
            None
        } else {
            self.make_current().ok()
        };
        let (enc, nvenc) = (self.encoder, &self.nvenc);
        if !enc.is_null() {
            self.flush();
            for slot in &self.slots {
                // SAFETY: each handle was made by this session and is freed once, here, while
                // the session is still open. Statuses are ignored: nothing more can be done.
                unsafe {
                    if !slot.mapped.is_null() {
                        (nvenc.unmap)(enc, slot.mapped);
                    }
                    if !slot.registered.is_null() {
                        (nvenc.unregister)(enc, slot.registered);
                    }
                    if !slot.bitstream.is_null() {
                        (nvenc.destroy_bitstream)(enc, slot.bitstream);
                    }
                }
            }
            // SAFETY: the session is destroyed once, after its resources.
            unsafe { (nvenc.destroy)(enc) };
        }
        if current.is_some() {
            for slot in self.slots.iter().filter(|s| s.device != 0) {
                // SAFETY: memory this context allocated, freed once with it current, after
                // NVENC let go of it.
                unsafe { (self.cuda.mem_free)(slot.device) };
            }
        }
        drop(current);
        if !self.context.is_null() {
            // SAFETY: the context this session made, destroyed once, after all its memory.
            unsafe { (self.cuda.ctx_destroy)(self.context) };
        }
    }
}
