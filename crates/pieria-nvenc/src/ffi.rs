// The declarations in this file are translated by hand from NVIDIA's `nvEncodeAPI.h`, NVENC API
// 12.1, as published in nv-codec-headers at tag n12.1.14.1 (commit 7c8e7fc751f8). Only what
// Pieria uses is translated: structure fields it never sets are kept as opaque runs of the same
// size and alignment, and must stay zero. The header's notice:
//
// Copyright (c) 2010-2023 NVIDIA Corporation
//
// Permission is hereby granted, free of charge, to any person
// obtaining a copy of this software and associated documentation
// files (the "Software"), to deal in the Software without
// restriction, including without limitation the rights to use,
// copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the software, and to permit persons to whom the
// software is furnished to do so, subject to the following
// conditions:
//
// The above copyright notice and this permission notice shall be
// included in all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
// EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES
// OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT
// HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
// WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
// FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
// OTHER DEALINGS IN THE SOFTWARE.

//! NVENC's interface as `#[repr(C)]` Rust, for 64-bit targets. The sizes and field offsets are
//! checked at build time against the values the header gives on x86-64 Linux, so a slip in the
//! translation fails the build instead of corrupting the driver's memory. Pointer-sized arrays
//! the header reserves are `u64` here: the same size and alignment on 64-bit targets, and
//! zero, as the header asks, without `unsafe` to make them.

pub(crate) mod codec;
pub(crate) mod cuda;
pub(crate) mod cuvid;

use std::ffi::c_void;
use std::mem::{align_of, offset_of, size_of};

pub(crate) use codec::{
    AV1_PROFILE_MAIN, CODEC_AV1, CODEC_HEVC, GetEncodeCaps, GetEncodeGuids, HEVC_PROFILE_MAIN,
    HEVC_PROFILE_MAIN10,
};

#[cfg(not(target_pointer_width = "64"))]
compile_error!("NVENC's structures are laid out here for 64-bit targets only");

/// `NVENCAPI_MAJOR_VERSION` and `NVENCAPI_MINOR_VERSION`.
pub(crate) const API_MAJOR: u32 = 12;
pub(crate) const API_MINOR: u32 = 1;
/// `NVENCAPI_VERSION`.
pub(crate) const API_VERSION: u32 = API_MAJOR | (API_MINOR << 24);

/// `NVENCAPI_STRUCT_VERSION(ver)`.
pub(crate) const fn struct_version(ver: u32) -> u32 {
    API_VERSION | (ver << 16) | (0x7 << 28)
}

pub(crate) const FUNCTION_LIST_VER: u32 = struct_version(2);
pub(crate) const OPEN_SESSION_EX_VER: u32 = struct_version(1);
pub(crate) const PRESET_CONFIG_VER: u32 = struct_version(4) | (1 << 31);
pub(crate) const CONFIG_VER: u32 = struct_version(8) | (1 << 31);
pub(crate) const RC_PARAMS_VER: u32 = struct_version(1);
pub(crate) const INITIALIZE_PARAMS_VER: u32 = struct_version(6) | (1 << 31);
pub(crate) const CREATE_BITSTREAM_BUFFER_VER: u32 = struct_version(1);
pub(crate) const REGISTER_RESOURCE_VER: u32 = struct_version(4);
pub(crate) const MAP_INPUT_RESOURCE_VER: u32 = struct_version(4);
pub(crate) const PIC_PARAMS_VER: u32 = struct_version(6) | (1 << 31);
pub(crate) const LOCK_BITSTREAM_VER: u32 = struct_version(1) | (1 << 31);
pub(crate) const SEQUENCE_PARAM_PAYLOAD_VER: u32 = struct_version(1);

/// `GUID`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl Guid {
    const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Self {
            data1,
            data2,
            data3,
            data4,
        }
    }
}

#[rustfmt::skip]
pub(crate) const CODEC_H264: Guid =
    Guid::new(0x6bc8_2762, 0x4e63, 0x4ca4, [0xaa, 0x85, 0x1e, 0x50, 0xf3, 0x21, 0xf6, 0xbf]);
#[rustfmt::skip]
pub(crate) const H264_PROFILE_HIGH: Guid =
    Guid::new(0xe7cb_c309, 0x4f7a, 0x4b89, [0xaf, 0x2a, 0xd5, 0x37, 0xc9, 0x2b, 0xe3, 0x10]);
/// `NV_ENC_PRESET_P1_GUID` to `NV_ENC_PRESET_P7_GUID`, fastest first.
#[rustfmt::skip]
pub(crate) const PRESETS: [Guid; 7] = [
    Guid::new(0xfc0a_8d3e, 0x45f8, 0x4cf8, [0x80, 0xc7, 0x29, 0x88, 0x71, 0x59, 0x0e, 0xbf]),
    Guid::new(0xf581_cfb8, 0x88d6, 0x4381, [0x93, 0xf0, 0xdf, 0x13, 0xf9, 0xc2, 0x7d, 0xab]),
    Guid::new(0x3685_0110, 0x3a07, 0x441f, [0x94, 0xd5, 0x36, 0x70, 0x63, 0x1f, 0x91, 0xf6]),
    Guid::new(0x90a7_b826, 0xdf06, 0x4862, [0xb9, 0xd2, 0xcd, 0x6d, 0x73, 0xa0, 0x86, 0x81]),
    Guid::new(0x21c6_e6b4, 0x297a, 0x4cba, [0x99, 0x8f, 0xb6, 0xcb, 0xde, 0x72, 0xad, 0xe3]),
    Guid::new(0x8e75_c279, 0x6299, 0x4ab6, [0x83, 0x02, 0x0b, 0x21, 0x5a, 0x33, 0x5c, 0xf5]),
    Guid::new(0x8484_8c12, 0x6f71, 0x4c13, [0x93, 0x1b, 0x53, 0xe2, 0x83, 0xf5, 0x79, 0x74]),
];

// NV_ENC_PARAMS_RC_MODE.
pub(crate) const RC_CONSTQP: u32 = 0x0;
pub(crate) const RC_VBR: u32 = 0x1;
pub(crate) const RC_CBR: u32 = 0x2;
// NV_ENC_RC_PARAMS's bit fields, the first declared in the lowest bit.
pub(crate) const RC_ENABLE_AQ: u32 = 1 << 3;
pub(crate) const RC_ENABLE_LOOKAHEAD: u32 = 1 << 5;
pub(crate) const RC_DISABLE_IADAPT: u32 = 1 << 6;
// NV_ENC_CONFIG_H264's bit fields.
pub(crate) const H264_OUTPUT_AUD: u32 = 1 << 6;
pub(crate) const H264_DISABLE_SPSPPS: u32 = 1 << 7;
pub(crate) const H264_REPEAT_SPSPPS: u32 = 1 << 12;
// NV_ENC_TUNING_INFO.
pub(crate) const TUNING_HIGH_QUALITY: u32 = 1;
pub(crate) const TUNING_LOW_LATENCY: u32 = 2;
pub(crate) const TUNING_ULTRA_LOW_LATENCY: u32 = 3;
// NV_ENC_BUFFER_FORMAT, NV_ENC_PIC_STRUCT, NV_ENC_PIC_FLAGS.
pub(crate) const BUFFER_FORMAT_NV12: u32 = 0x1;
/// `NV_ENC_BUFFER_FORMAT_YUV420_10BIT`: P010, each sample in the top ten bits of 16.
pub(crate) const BUFFER_FORMAT_YUV420_10BIT: u32 = 0x1_0000;
pub(crate) const PIC_STRUCT_FRAME: u32 = 0x1;
pub(crate) const PIC_FLAG_FORCEIDR: u32 = 0x2;
pub(crate) const PIC_FLAG_EOS: u32 = 0x8;
// NV_ENC_INPUT_RESOURCE_TYPE, NV_ENC_BUFFER_USAGE, NV_ENC_DEVICE_TYPE.
pub(crate) const RESOURCE_CUDA_DEVICE_PTR: u32 = 0x1;
pub(crate) const USAGE_INPUT_IMAGE: u32 = 0x0;
pub(crate) const DEVICE_TYPE_CUDA: u32 = 0x1;

/// `NVENCSTATUS`'s values, from `NV_ENC_SUCCESS` (0) on.
pub(crate) const STATUS_NAMES: [&str; 27] = [
    "NV_ENC_SUCCESS",
    "NV_ENC_ERR_NO_ENCODE_DEVICE",
    "NV_ENC_ERR_UNSUPPORTED_DEVICE",
    "NV_ENC_ERR_INVALID_ENCODERDEVICE",
    "NV_ENC_ERR_INVALID_DEVICE",
    "NV_ENC_ERR_DEVICE_NOT_EXIST",
    "NV_ENC_ERR_INVALID_PTR",
    "NV_ENC_ERR_INVALID_EVENT",
    "NV_ENC_ERR_INVALID_PARAM",
    "NV_ENC_ERR_INVALID_CALL",
    "NV_ENC_ERR_OUT_OF_MEMORY",
    "NV_ENC_ERR_ENCODER_NOT_INITIALIZED",
    "NV_ENC_ERR_UNSUPPORTED_PARAM",
    "NV_ENC_ERR_LOCK_BUSY",
    "NV_ENC_ERR_NOT_ENOUGH_BUFFER",
    "NV_ENC_ERR_INVALID_VERSION",
    "NV_ENC_ERR_MAP_FAILED",
    "NV_ENC_ERR_NEED_MORE_INPUT",
    "NV_ENC_ERR_ENCODER_BUSY",
    "NV_ENC_ERR_EVENT_NOT_REGISTERD",
    "NV_ENC_ERR_GENERIC",
    "NV_ENC_ERR_INCOMPATIBLE_CLIENT_KEY",
    "NV_ENC_ERR_UNIMPLEMENTED",
    "NV_ENC_ERR_RESOURCE_REGISTER_FAILED",
    "NV_ENC_ERR_RESOURCE_NOT_REGISTERED",
    "NV_ENC_ERR_RESOURCE_NOT_MAPPED",
    "NV_ENC_ERR_NEED_MORE_OUTPUT",
];
pub(crate) const SUCCESS: u32 = 0;
pub(crate) const ERR_NEED_MORE_INPUT: u32 = 17;

/// `NV_ENC_QP`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Qp {
    pub inter_p: u32,
    pub inter_b: u32,
    pub intra: u32,
}

/// `NV_ENC_RC_PARAMS`, through `lookaheadDepth`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct RcParams {
    pub version: u32,
    pub rate_control_mode: u32,
    pub const_qp: Qp,
    pub average_bit_rate: u32,
    pub max_bit_rate: u32,
    pub vbv_buffer_size: u32,
    pub vbv_initial_delay: u32,
    /// `enableMinQP` to `reservedBitFields`: the `RC_*` bits.
    pub flags: u32,
    pub min_qp: Qp,
    pub max_qp: Qp,
    pub initial_rc_qp: Qp,
    pub temporal_layer_idx_mask: u32,
    pub temporal_layer_qp: [u8; 8],
    pub target_quality: u8,
    pub target_quality_lsb: u8,
    pub lookahead_depth: u16,
    /// `lowDelayKeyFrameScale` to `reserved[4]`.
    pub rest: [u8; 36],
}

/// `NV_ENC_CONFIG_H264`, through `idrPeriod`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ConfigH264 {
    /// `enableTemporalSVC` to `reservedBitFields`: the `H264_*` bits.
    pub flags: u32,
    pub level: u32,
    pub idr_period: u32,
    /// `separateColourPlaneFlag` to `reserved1[267]`.
    pub rest: [u32; 317],
    pub reserved2: [u64; 64],
}

/// `NV_ENC_CONFIG`. The header's `encodeCodecConfig` is a union whose largest member is
/// [`ConfigH264`], so the H.264 member stands in for it with the union's size and alignment;
/// the H.265 and AV1 members are set through its words (`codec`).
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Config {
    pub version: u32,
    pub profile_guid: Guid,
    pub gop_length: u32,
    pub frame_interval_p: i32,
    pub mono_chrome_encoding: u32,
    pub frame_field_mode: u32,
    pub mv_precision: u32,
    pub rc_params: RcParams,
    pub h264: ConfigH264,
    pub reserved: [u32; 278],
    pub reserved2: [u64; 64],
}

/// `NV_ENC_PRESET_CONFIG`.
#[repr(C)]
pub(crate) struct PresetConfig {
    pub version: u32,
    pub preset_cfg: Config,
    pub reserved1: [u32; 255],
    pub reserved2: [u64; 64],
}

/// `NV_ENC_INITIALIZE_PARAMS`.
#[repr(C)]
pub(crate) struct InitializeParams {
    pub version: u32,
    pub encode_guid: Guid,
    pub preset_guid: Guid,
    pub encode_width: u32,
    pub encode_height: u32,
    pub dar_width: u32,
    pub dar_height: u32,
    pub frame_rate_num: u32,
    pub frame_rate_den: u32,
    pub enable_encode_async: u32,
    pub enable_ptd: u32,
    /// `reportSliceOffsets` to `reservedBitFields`.
    pub flags: u32,
    pub priv_data_size: u32,
    pub priv_data: *mut c_void,
    pub encode_config: *mut Config,
    pub max_encode_width: u32,
    pub max_encode_height: u32,
    /// `maxMEHintCountsPerBlock[2]`.
    pub max_me_hint_counts: [u32; 8],
    pub tuning_info: u32,
    pub buffer_format: u32,
    pub num_state_buffers: u32,
    pub output_stats_level: u32,
    pub reserved: [u32; 285],
    pub reserved2: [u64; 64],
}

/// `NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS`.
#[repr(C)]
pub(crate) struct OpenSessionExParams {
    pub version: u32,
    pub device_type: u32,
    pub device: *mut c_void,
    pub reserved: *mut c_void,
    pub api_version: u32,
    pub reserved1: [u32; 253],
    pub reserved2: [u64; 64],
}

/// `NV_ENC_CREATE_BITSTREAM_BUFFER`.
#[repr(C)]
pub(crate) struct CreateBitstreamBuffer {
    pub version: u32,
    pub size: u32,
    pub memory_heap: u32,
    pub reserved: u32,
    pub bitstream_buffer: *mut c_void,
    pub bitstream_buffer_ptr: *mut c_void,
    pub reserved1: [u32; 58],
    pub reserved2: [u64; 64],
}

/// `NV_ENC_REGISTER_RESOURCE`.
#[repr(C)]
pub(crate) struct RegisterResource {
    pub version: u32,
    pub resource_type: u32,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub sub_resource_index: u32,
    pub resource_to_register: *mut c_void,
    pub registered_resource: *mut c_void,
    pub buffer_format: u32,
    pub buffer_usage: u32,
    pub input_fence_point: *mut c_void,
    pub chroma_offset: [u32; 2],
    pub reserved1: [u32; 245],
    pub reserved2: [u64; 61],
}

/// `NV_ENC_MAP_INPUT_RESOURCE`.
#[repr(C)]
pub(crate) struct MapInputResource {
    pub version: u32,
    pub sub_resource_index: u32,
    pub input_resource: *mut c_void,
    pub registered_resource: *mut c_void,
    pub mapped_resource: *mut c_void,
    pub mapped_buffer_fmt: u32,
    pub reserved1: [u32; 251],
    pub reserved2: [u64; 63],
}

/// `NV_ENC_PIC_PARAMS`, through `pictureType`.
#[repr(C)]
pub(crate) struct PicParams {
    pub version: u32,
    pub input_width: u32,
    pub input_height: u32,
    pub input_pitch: u32,
    pub encode_pic_flags: u32,
    pub frame_idx: u32,
    pub input_time_stamp: u64,
    pub input_duration: u64,
    pub input_buffer: *mut c_void,
    pub output_bitstream: *mut c_void,
    pub completion_event: *mut c_void,
    pub buffer_fmt: u32,
    pub picture_struct: u32,
    pub picture_type: u32,
    /// `codecPicParams` to `reserved4[57]`, holding no pointer Pieria sets.
    pub rest: [u64; 410],
}

/// `NV_ENC_LOCK_BITSTREAM`, through `pictureStruct`.
#[repr(C)]
pub(crate) struct LockBitstream {
    pub version: u32,
    /// `doNotWait` to `reservedBitFields`.
    pub flags: u32,
    pub output_bitstream: *mut c_void,
    pub slice_offsets: *mut u32,
    pub frame_idx: u32,
    pub hw_encode_status: u32,
    pub num_slices: u32,
    pub bitstream_size_in_bytes: u32,
    pub output_time_stamp: u64,
    pub output_duration: u64,
    pub bitstream_buffer_ptr: *mut c_void,
    pub picture_type: u32,
    pub picture_struct: u32,
    /// `frameAvgQP` to `reservedInternal[8]`, holding no pointer Pieria sets.
    pub rest: [u64; 185],
}

/// `NV_ENC_SEQUENCE_PARAM_PAYLOAD`.
#[repr(C)]
pub(crate) struct SequenceParamPayload {
    pub version: u32,
    pub in_buffer_size: u32,
    pub sps_id: u32,
    pub pps_id: u32,
    pub sps_pps_buffer: *mut c_void,
    pub out_sps_pps_payload_size: *mut u32,
    pub reserved: [u32; 250],
    pub reserved2: [u64; 64],
}

type Session = *mut c_void;
pub(crate) type OpenEncodeSessionEx =
    unsafe extern "C" fn(*mut OpenSessionExParams, *mut Session) -> u32;
pub(crate) type GetEncodePresetConfigEx =
    unsafe extern "C" fn(Session, Guid, Guid, u32, *mut PresetConfig) -> u32;
pub(crate) type InitializeEncoder = unsafe extern "C" fn(Session, *mut InitializeParams) -> u32;
pub(crate) type CreateBitstream = unsafe extern "C" fn(Session, *mut CreateBitstreamBuffer) -> u32;
pub(crate) type WithPointer = unsafe extern "C" fn(Session, *mut c_void) -> u32;
pub(crate) type EncodePicture = unsafe extern "C" fn(Session, *mut PicParams) -> u32;
pub(crate) type Lock = unsafe extern "C" fn(Session, *mut LockBitstream) -> u32;
pub(crate) type GetSequenceParams = unsafe extern "C" fn(Session, *mut SequenceParamPayload) -> u32;
pub(crate) type MapInput = unsafe extern "C" fn(Session, *mut MapInputResource) -> u32;
pub(crate) type Register = unsafe extern "C" fn(Session, *mut RegisterResource) -> u32;
pub(crate) type DestroyEncoder = unsafe extern "C" fn(Session) -> u32;
/// `NvEncodeAPICreateInstance`, exported by the driver's library.
pub(crate) type CreateInstance = unsafe extern "C" fn(*mut FunctionList) -> u32;
/// `NvEncodeAPIGetMaxSupportedVersion`: `(major << 4) | minor`.
pub(crate) type GetMaxSupportedVersion = unsafe extern "C" fn(*mut u32) -> u32;

/// `NV_ENCODE_API_FUNCTION_LIST`, naming the entries Pieria calls.
#[repr(C)]
pub(crate) struct FunctionList {
    pub version: u32,
    pub reserved: u32,
    /// `nvEncOpenEncodeSession` to `nvEncGetEncodeProfileGUIDs`.
    pub skip1: [usize; 4],
    pub get_encode_guids: Option<GetEncodeGuids>,
    /// `nvEncGetInputFormatCount`, `nvEncGetInputFormats`.
    pub skip1b: [usize; 2],
    pub get_encode_caps: Option<GetEncodeCaps>,
    /// `nvEncGetEncodePresetCount` to `nvEncGetEncodePresetConfig`.
    pub skip1c: [usize; 3],
    pub initialize_encoder: Option<InitializeEncoder>,
    /// `nvEncCreateInputBuffer`, `nvEncDestroyInputBuffer`.
    pub skip2: [usize; 2],
    pub create_bitstream_buffer: Option<CreateBitstream>,
    pub destroy_bitstream_buffer: Option<WithPointer>,
    pub encode_picture: Option<EncodePicture>,
    pub lock_bitstream: Option<Lock>,
    pub unlock_bitstream: Option<WithPointer>,
    /// `nvEncLockInputBuffer` to `nvEncGetEncodeStats`.
    pub skip3: [usize; 3],
    pub get_sequence_params: Option<GetSequenceParams>,
    /// `nvEncRegisterAsyncEvent`, `nvEncUnregisterAsyncEvent`.
    pub skip4: [usize; 2],
    pub map_input_resource: Option<MapInput>,
    pub unmap_input_resource: Option<WithPointer>,
    pub destroy_encoder: Option<DestroyEncoder>,
    /// `nvEncInvalidateRefFrames`.
    pub skip5: usize,
    pub open_encode_session_ex: Option<OpenEncodeSessionEx>,
    pub register_resource: Option<Register>,
    pub unregister_resource: Option<WithPointer>,
    /// `nvEncReconfigureEncoder` to `nvEncSetIOCudaStreams`.
    pub skip6: [usize; 7],
    pub get_encode_preset_config_ex: Option<GetEncodePresetConfigEx>,
    /// `nvEncGetSequenceParamEx` to `reserved2[275]`.
    pub skip7: [usize; 278],
}

/// Sizes and alignments as the header gives them on x86-64 Linux, and the offsets of fields
/// that follow padding or an opaque run, where a slip would show.
const _: () = {
    assert!(size_of::<Guid>() == 16 && align_of::<Guid>() == 4);
    assert!(size_of::<RcParams>() == 128 && offset_of!(RcParams, lookahead_depth) == 90);
    assert!(size_of::<ConfigH264>() == 1792 && align_of::<ConfigH264>() == 8);
    assert!(offset_of!(Config, rc_params) == 40 && offset_of!(Config, h264) == 168);
    assert!(offset_of!(Config, reserved2) == 3072 && size_of::<Config>() == 3584);
    assert!(offset_of!(PresetConfig, preset_cfg) == 8 && size_of::<PresetConfig>() == 5128);
    assert!(offset_of!(PresetConfig, reserved2) == 4616);
    assert!(offset_of!(InitializeParams, enable_ptd) == 64);
    assert!(offset_of!(InitializeParams, priv_data) == 80);
    assert!(offset_of!(InitializeParams, encode_config) == 88);
    assert!(offset_of!(InitializeParams, tuning_info) == 136);
    assert!(offset_of!(InitializeParams, reserved2) == 1296);
    assert!(size_of::<InitializeParams>() == 1808);
    assert!(offset_of!(OpenSessionExParams, api_version) == 24);
    assert!(size_of::<OpenSessionExParams>() == 1552);
    assert!(offset_of!(CreateBitstreamBuffer, reserved2) == 264);
    assert!(size_of::<CreateBitstreamBuffer>() == 776);
    assert!(offset_of!(RegisterResource, registered_resource) == 32);
    assert!(offset_of!(RegisterResource, input_fence_point) == 48);
    assert!(offset_of!(RegisterResource, reserved2) == 1048);
    assert!(size_of::<RegisterResource>() == 1536);
    assert!(offset_of!(MapInputResource, mapped_buffer_fmt) == 32);
    assert!(size_of::<MapInputResource>() == 1544);
    assert!(offset_of!(PicParams, input_time_stamp) == 24);
    assert!(offset_of!(PicParams, picture_type) == 72 && offset_of!(PicParams, rest) == 80);
    assert!(size_of::<PicParams>() == 3360);
    assert!(offset_of!(LockBitstream, bitstream_size_in_bytes) == 36);
    assert!(offset_of!(LockBitstream, bitstream_buffer_ptr) == 56);
    assert!(offset_of!(LockBitstream, rest) == 72 && size_of::<LockBitstream>() == 1552);
    assert!(offset_of!(SequenceParamPayload, out_sps_pps_payload_size) == 24);
    assert!(size_of::<SequenceParamPayload>() == 1544);
    assert!(offset_of!(FunctionList, get_encode_guids) == 40);
    assert!(offset_of!(FunctionList, get_encode_caps) == 64);
    assert!(offset_of!(FunctionList, initialize_encoder) == 96);
    assert!(offset_of!(FunctionList, create_bitstream_buffer) == 120);
    assert!(offset_of!(FunctionList, encode_picture) == 136);
    assert!(offset_of!(FunctionList, get_sequence_params) == 184);
    assert!(offset_of!(FunctionList, map_input_resource) == 208);
    assert!(offset_of!(FunctionList, destroy_encoder) == 224);
    assert!(offset_of!(FunctionList, open_encode_session_ex) == 240);
    assert!(offset_of!(FunctionList, unregister_resource) == 256);
    assert!(offset_of!(FunctionList, get_encode_preset_config_ex) == 320);
    assert!(size_of::<FunctionList>() == 2552);
};

#[cfg(test)]
mod tests;
