//! Names and decodings for the numbers drivers answer with. Any value may come back, so each
//! function has a fallback that shows the number itself.

use std::ffi::c_char;

use ash::vk::{DriverId as D, Format as F, Result as R};

/// Text from a fixed-size C string array in a driver's answer: up to the first NUL, or the whole
/// array where the driver left none, with invalid UTF-8 replaced.
pub(crate) fn text(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars
        .iter()
        .map(|&c| u8::from_ne_bytes(c.to_ne_bytes()))
        .take_while(|&b| b != 0)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A Vulkan version number (`VK_MAKE_API_VERSION`) as `major.minor.patch`.
pub(crate) fn api_version(v: u32) -> String {
    format!("{}.{}.{}", (v >> 22) & 0x7f, (v >> 12) & 0x3ff, v & 0xfff)
}

/// A driver version, decoded as its vendor packs it: NVIDIA in 10, 8 and 8 bits (and 6 for a
/// build number it leaves at 0), everyone else as a Vulkan version.
pub(crate) fn driver_version(vendor_id: u32, v: u32) -> String {
    if vendor_id == 0x10de {
        format!("{}.{}.{:02}", v >> 22, (v >> 14) & 0xff, (v >> 6) & 0xff)
    } else {
        format!("{}.{}.{}", v >> 22, (v >> 12) & 0x3ff, v & 0xfff)
    }
}

/// The vendor of a PCI vendor ID (or Khronos vendor ID, for software drivers).
pub(crate) fn vendor(id: u32) -> String {
    let name = match id {
        0x10de => "nvidia",
        0x1002 => "amd",
        0x8086 => "intel",
        0x106b => "apple",
        0x13b5 => "arm",
        0x5143 => "qualcomm",
        0x1_0005 => "mesa",
        _ => return format!("0x{id:04x}"),
    };
    name.to_owned()
}

/// `VkPhysicalDeviceType`.
pub(crate) fn device_kind(kind: i32) -> String {
    let name = match kind {
        1 => "integrated",
        2 => "discrete",
        3 => "virtual",
        4 => "cpu",
        _ => "other",
    };
    name.to_owned()
}

const DRIVERS: [(D, &str); 8] = [
    (D::AMD_OPEN_SOURCE, "amd-open-source"),
    (D::AMD_PROPRIETARY, "amd-proprietary"),
    (D::MESA_RADV, "mesa-radv"),
    (D::NVIDIA_PROPRIETARY, "nvidia-proprietary"),
    (D::INTEL_OPEN_SOURCE_MESA, "intel-mesa"),
    (D::MESA_LLVMPIPE, "mesa-llvmpipe"),
    (D::MESA_NVK, "mesa-nvk"),
    (D::MOLTENVK, "moltenvk"),
];

/// `VkDriverId`.
pub(crate) fn driver_id(id: i32) -> String {
    DRIVERS
        .iter()
        .find(|(d, _)| d.as_raw() == id)
        .map_or_else(|| format!("driver-{id}"), |(_, name)| (*name).to_owned())
}

/// The results a call Pieria makes can fail with, short of a profile not being supported.
const RESULTS: [(R, &str); 6] = [
    (R::ERROR_OUT_OF_HOST_MEMORY, "VK_ERROR_OUT_OF_HOST_MEMORY"),
    (
        R::ERROR_OUT_OF_DEVICE_MEMORY,
        "VK_ERROR_OUT_OF_DEVICE_MEMORY",
    ),
    (
        R::ERROR_INITIALIZATION_FAILED,
        "VK_ERROR_INITIALIZATION_FAILED",
    ),
    (R::ERROR_DEVICE_LOST, "VK_ERROR_DEVICE_LOST"),
    (R::ERROR_INCOMPATIBLE_DRIVER, "VK_ERROR_INCOMPATIBLE_DRIVER"),
    (R::ERROR_UNKNOWN, "VK_ERROR_UNKNOWN"),
];

/// A `VkResult` by its name in the specification.
pub(crate) fn result(code: i32) -> String {
    RESULTS
        .iter()
        .find(|(r, _)| r.as_raw() == code)
        .map_or_else(
            || format!("VkResult({code})"),
            |(_, name)| (*name).to_owned(),
        )
}

/// The formats video drivers offer for 4:2:0, 4:2:2 and 4:4:4 pictures of 8 to 16 bits.
const FORMATS: [(F, &str); 10] = [
    (F::G8_B8R8_2PLANE_420_UNORM, "G8_B8R8_2PLANE_420_UNORM"),
    (
        F::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16,
        "G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16",
    ),
    (
        F::G12X4_B12X4R12X4_2PLANE_420_UNORM_3PACK16,
        "G12X4_B12X4R12X4_2PLANE_420_UNORM_3PACK16",
    ),
    (
        F::G16_B16R16_2PLANE_420_UNORM,
        "G16_B16R16_2PLANE_420_UNORM",
    ),
    (F::G8_B8R8_2PLANE_422_UNORM, "G8_B8R8_2PLANE_422_UNORM"),
    (
        F::G10X6_B10X6R10X6_2PLANE_422_UNORM_3PACK16,
        "G10X6_B10X6R10X6_2PLANE_422_UNORM_3PACK16",
    ),
    (F::G8_B8R8_2PLANE_444_UNORM, "G8_B8R8_2PLANE_444_UNORM"),
    (
        F::G10X6_B10X6R10X6_2PLANE_444_UNORM_3PACK16,
        "G10X6_B10X6R10X6_2PLANE_444_UNORM_3PACK16",
    ),
    (
        F::G12X4_B12X4R12X4_2PLANE_444_UNORM_3PACK16,
        "G12X4_B12X4R12X4_2PLANE_444_UNORM_3PACK16",
    ),
    (
        F::G16_B16R16_2PLANE_444_UNORM,
        "G16_B16R16_2PLANE_444_UNORM",
    ),
];

/// A `VkFormat` by its name in the specification without the `VK_FORMAT_` prefix, or its number.
pub(crate) fn format(code: i32) -> String {
    FORMATS
        .iter()
        .find(|(f, _)| f.as_raw() == code)
        .map_or_else(
            || format!("VkFormat({code})"),
            |(_, name)| (*name).to_owned(),
        )
}

/// The set bits of `flags` by name, with any bit not in `names` as its hexadecimal value.
pub(crate) fn flags(flags: u32, names: &[(u32, &str)]) -> Vec<String> {
    (0..32)
        .map(|shift| 1u32 << shift)
        .filter(|bit| flags & bit != 0)
        .map(|bit| {
            names
                .iter()
                .find(|(b, _)| *b == bit)
                .map_or_else(|| format!("0x{bit:08x}"), |(_, name)| (*name).to_owned())
        })
        .collect()
}

/// `VkVideoEncodeRateControlModeFlagBitsKHR`.
pub(crate) const RATE_CONTROL: [(u32, &str); 3] = [(0x1, "disabled"), (0x2, "cbr"), (0x4, "vbr")];

/// `VkVideoDecodeCapabilityFlagBitsKHR`.
pub(crate) const DECODE_FLAGS: [(u32, &str); 2] = [(0x1, "coincide"), (0x2, "distinct")];
