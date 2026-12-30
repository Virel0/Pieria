//! The few CUDA driver API calls Pieria makes, declared from NVIDIA's CUDA Driver API reference
//! (docs.nvidia.com/cuda/cuda-driver-api): the signatures from its function pages, the
//! `CUDA_MEMCPY2D_v2` layout from its structure page, and the values of `CUmemorytype`,
//! `CUctx_flags` and `CUresult` from its type page. Functions whose 64-bit form the reference calls the `_v2`
//! variant (`cuGetProcAddress`'s page names `cuMemAlloc_v2` as the example) are looked up by
//! that exported name; `cuCtxCreate_v2` takes the three arguments the reference gave
//! `cuCtxCreate` before its later variants were added. `cuCtxPushCurrent_v2` and
//! `cuCtxPopCurrent_v2` take a context and a place for one, as the reference's context pages
//! give them.

use std::ffi::{c_char, c_void};
use std::mem::{offset_of, size_of};

/// `CUdeviceptr`: an unsigned integer the size of a pointer.
pub(crate) type DevicePtr = u64;

pub(crate) const SUCCESS: u32 = 0;
pub(crate) const ERROR_NO_DEVICE: u32 = 100;
pub(crate) const ERROR_NOT_SUPPORTED: u32 = 801;
/// `CU_CTX_SCHED_BLOCKING_SYNC`: a thread that waits for the GPU sleeps until it's done. By
/// default one that waits may keep a processor busy instead.
pub(crate) const CTX_SCHED_BLOCKING_SYNC: u32 = 0x04;
pub(crate) const MEMORYTYPE_HOST: u32 = 0x01;
pub(crate) const MEMORYTYPE_DEVICE: u32 = 0x02;

pub(crate) type Init = unsafe extern "C" fn(u32) -> u32;
pub(crate) type DeviceGetCount = unsafe extern "C" fn(*mut i32) -> u32;
pub(crate) type DeviceGet = unsafe extern "C" fn(*mut i32, i32) -> u32;
pub(crate) type DeviceGetName = unsafe extern "C" fn(*mut c_char, i32, i32) -> u32;
pub(crate) type CtxCreate = unsafe extern "C" fn(*mut *mut c_void, u32, i32) -> u32;
pub(crate) type CtxDestroy = unsafe extern "C" fn(*mut c_void) -> u32;
pub(crate) type CtxPushCurrent = unsafe extern "C" fn(*mut c_void) -> u32;
pub(crate) type CtxPopCurrent = unsafe extern "C" fn(*mut *mut c_void) -> u32;
pub(crate) type MemAllocPitch =
    unsafe extern "C" fn(*mut DevicePtr, *mut usize, usize, usize, u32) -> u32;
pub(crate) type MemFree = unsafe extern "C" fn(DevicePtr) -> u32;
pub(crate) type Memcpy2d = unsafe extern "C" fn(*const Memcpy2D) -> u32;
/// Null names the context's default stream.
pub(crate) type StreamSynchronize = unsafe extern "C" fn(*mut c_void) -> u32;
pub(crate) type ModuleLoadData = unsafe extern "C" fn(*mut *mut c_void, *const c_void) -> u32;
pub(crate) type ModuleGetFunction =
    unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *const c_char) -> u32;
/// The function, the grid's blocks and a block's threads in three dimensions each, the shared memory,
/// the stream, a pointer to each parameter, and extra options.
pub(crate) type LaunchKernel = unsafe extern "C" fn(
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    *mut c_void,
    *mut *const c_void,
    *mut *mut c_void,
) -> u32;

/// `CUDA_MEMCPY2D_v2`.
#[repr(C)]
pub(crate) struct Memcpy2D {
    pub src_x_in_bytes: usize,
    pub src_y: usize,
    pub src_memory_type: u32,
    pub src_host: *const c_void,
    pub src_device: DevicePtr,
    pub src_array: *mut c_void,
    pub src_pitch: usize,
    pub dst_x_in_bytes: usize,
    pub dst_y: usize,
    pub dst_memory_type: u32,
    pub dst_host: *mut c_void,
    pub dst_device: DevicePtr,
    pub dst_array: *mut c_void,
    pub dst_pitch: usize,
    pub width_in_bytes: usize,
    pub height: usize,
}

const _: () = {
    assert!(offset_of!(Memcpy2D, src_host) == 24 && offset_of!(Memcpy2D, dst_x_in_bytes) == 56);
    assert!(offset_of!(Memcpy2D, dst_host) == 80 && size_of::<Memcpy2D>() == 128);
};
