//! Loading NVIDIA's libraries and looking up the functions Pieria calls.

use libloading::Library;

use super::nvenc_ok;
use crate::Error;
use crate::ffi::{self, cuda, cuvid};

/// The CUDA functions Pieria calls.
pub(super) struct Cuda {
    pub(super) init: cuda::Init,
    pub(super) device_get_count: cuda::DeviceGetCount,
    pub(super) device_get: cuda::DeviceGet,
    pub(super) device_get_name: cuda::DeviceGetName,
    pub(super) ctx_create: cuda::CtxCreate,
    pub(super) ctx_destroy: cuda::CtxDestroy,
    pub(super) ctx_push: cuda::CtxPushCurrent,
    pub(super) ctx_pop: cuda::CtxPopCurrent,
    pub(super) mem_alloc_pitch: cuda::MemAllocPitch,
    pub(super) mem_free: cuda::MemFree,
    pub(super) memcpy_2d: cuda::Memcpy2d,
    pub(super) stream_synchronize: cuda::StreamSynchronize,
    pub(super) module_load_data: cuda::ModuleLoadData,
    pub(super) module_get_function: cuda::ModuleGetFunction,
    pub(super) launch_kernel: cuda::LaunchKernel,
}

/// The NVDEC functions Pieria calls.
pub(super) struct Cuvid {
    pub(super) get_caps: cuvid::GetDecoderCaps,
    pub(super) create: cuvid::CreateDecoder,
    pub(super) destroy: cuvid::DestroyDecoder,
    pub(super) decode: cuvid::DecodePicture,
    pub(super) status: cuvid::GetDecodeStatus,
    pub(super) map: cuvid::MapVideoFrame,
    pub(super) unmap: cuvid::UnmapVideoFrame,
}

/// The NVENC functions Pieria calls, from the driver's function list.
pub(super) struct Nvenc {
    pub(super) open_session: ffi::OpenEncodeSessionEx,
    pub(super) encode_guids: ffi::GetEncodeGuids,
    pub(super) encode_caps: ffi::GetEncodeCaps,
    pub(super) preset_config: ffi::GetEncodePresetConfigEx,
    pub(super) initialize: ffi::InitializeEncoder,
    pub(super) create_bitstream: ffi::CreateBitstream,
    pub(super) destroy_bitstream: ffi::WithPointer,
    pub(super) encode: ffi::EncodePicture,
    pub(super) lock: ffi::Lock,
    pub(super) unlock: ffi::WithPointer,
    pub(super) sequence_params: ffi::GetSequenceParams,
    pub(super) map: ffi::MapInput,
    pub(super) unmap: ffi::WithPointer,
    pub(super) destroy: ffi::DestroyEncoder,
    pub(super) register: ffi::Register,
    pub(super) unregister: ffi::WithPointer,
}

/// Looks up `name` in `library` as a `T`.
fn symbol<T: Copy>(library: &Library, name: &[u8], what: &'static str) -> Result<T, Error> {
    // SAFETY: each `T` asked for is the signature NVIDIA documents for `name` (in `ffi`), and
    // the pointer is only called while a `Context` keeps `library` loaded.
    unsafe { library.get::<T>(name) }
        .map(|f| *f)
        .map_err(|_| Error::NoDriver(what))
}

pub(super) fn load(name: &str, what: &'static str) -> Result<Library, Error> {
    // SAFETY: loading runs the library's initialisers, as in any program using NVIDIA's
    // driver; only the driver's standard file name is loaded, from the system's search path.
    unsafe { Library::new(name) }.map_err(|_| Error::NoDriver(what))
}

fn present<T>(f: Option<T>) -> Result<T, Error> {
    f.ok_or(Error::Driver(
        "its function list lacks a function Pieria calls",
    ))
}

impl Cuda {
    pub(super) fn load(lib: &Library) -> Result<Self, Error> {
        let missing = "libcuda.so.1 lacks a function Pieria calls";
        Ok(Self {
            init: symbol(lib, b"cuInit\0", missing)?,
            device_get_count: symbol(lib, b"cuDeviceGetCount\0", missing)?,
            device_get: symbol(lib, b"cuDeviceGet\0", missing)?,
            device_get_name: symbol(lib, b"cuDeviceGetName\0", missing)?,
            ctx_create: symbol(lib, b"cuCtxCreate_v2\0", missing)?,
            ctx_destroy: symbol(lib, b"cuCtxDestroy_v2\0", missing)?,
            ctx_push: symbol(lib, b"cuCtxPushCurrent_v2\0", missing)?,
            ctx_pop: symbol(lib, b"cuCtxPopCurrent_v2\0", missing)?,
            mem_alloc_pitch: symbol(lib, b"cuMemAllocPitch_v2\0", missing)?,
            mem_free: symbol(lib, b"cuMemFree_v2\0", missing)?,
            memcpy_2d: symbol(lib, b"cuMemcpy2D_v2\0", missing)?,
            stream_synchronize: symbol(lib, b"cuStreamSynchronize\0", missing)?,
            module_load_data: symbol(lib, b"cuModuleLoadData\0", missing)?,
            module_get_function: symbol(lib, b"cuModuleGetFunction\0", missing)?,
            launch_kernel: symbol(lib, b"cuLaunchKernel\0", missing)?,
        })
    }
}

impl Cuvid {
    pub(super) fn load(lib: &Library) -> Result<Self, Error> {
        let missing = "libnvcuvid.so.1 lacks a function Pieria calls";
        Ok(Self {
            get_caps: symbol(lib, b"cuvidGetDecoderCaps\0", missing)?,
            create: symbol(lib, b"cuvidCreateDecoder\0", missing)?,
            destroy: symbol(lib, b"cuvidDestroyDecoder\0", missing)?,
            decode: symbol(lib, b"cuvidDecodePicture\0", missing)?,
            status: symbol(lib, b"cuvidGetDecodeStatus\0", missing)?,
            map: symbol(lib, b"cuvidMapVideoFrame64\0", missing)?,
            unmap: symbol(lib, b"cuvidUnmapVideoFrame64\0", missing)?,
        })
    }
}

impl Nvenc {
    pub(super) fn load(lib: &Library) -> Result<Self, Error> {
        let missing = "libnvidia-encode.so.1 lacks a function Pieria calls";
        let max_version: ffi::GetMaxSupportedVersion =
            symbol(lib, b"NvEncodeAPIGetMaxSupportedVersion\0", missing)?;
        let create: ffi::CreateInstance = symbol(lib, b"NvEncodeAPICreateInstance\0", missing)?;
        let mut version = 0;
        // SAFETY: the call writes one u32 through a pointer to a live local.
        nvenc_ok(
            unsafe { max_version(&mut version) },
            "NvEncodeAPIGetMaxSupportedVersion",
        )?;
        let offers = (version >> 4, version & 0xf);
        if offers < (ffi::API_MAJOR, ffi::API_MINOR) {
            return Err(Error::DriverTooOld { offers });
        }
        let mut list = empty_function_list();
        // SAFETY: `list` is a live NV_ENCODE_API_FUNCTION_LIST with its version set and every
        // entry null, which the driver fills in.
        nvenc_ok(unsafe { create(&mut list) }, "NvEncodeAPICreateInstance")?;
        Ok(Self {
            open_session: present(list.open_encode_session_ex)?,
            encode_guids: present(list.get_encode_guids)?,
            encode_caps: present(list.get_encode_caps)?,
            preset_config: present(list.get_encode_preset_config_ex)?,
            initialize: present(list.initialize_encoder)?,
            create_bitstream: present(list.create_bitstream_buffer)?,
            destroy_bitstream: present(list.destroy_bitstream_buffer)?,
            encode: present(list.encode_picture)?,
            lock: present(list.lock_bitstream)?,
            unlock: present(list.unlock_bitstream)?,
            sequence_params: present(list.get_sequence_params)?,
            map: present(list.map_input_resource)?,
            unmap: present(list.unmap_input_resource)?,
            destroy: present(list.destroy_encoder)?,
            register: present(list.register_resource)?,
            unregister: present(list.unregister_resource)?,
        })
    }
}

fn empty_function_list() -> ffi::FunctionList {
    ffi::FunctionList {
        version: ffi::FUNCTION_LIST_VER,
        reserved: 0,
        skip1: [0; 4],
        get_encode_guids: None,
        skip1b: [0; 2],
        get_encode_caps: None,
        skip1c: [0; 3],
        initialize_encoder: None,
        skip2: [0; 2],
        create_bitstream_buffer: None,
        destroy_bitstream_buffer: None,
        encode_picture: None,
        lock_bitstream: None,
        unlock_bitstream: None,
        skip3: [0; 3],
        get_sequence_params: None,
        skip4: [0; 2],
        map_input_resource: None,
        unmap_input_resource: None,
        destroy_encoder: None,
        skip5: 0,
        open_encode_session_ex: None,
        register_resource: None,
        unregister_resource: None,
        skip6: [0; 7],
        get_encode_preset_config_ex: None,
        skip7: [0; 278],
    }
}
