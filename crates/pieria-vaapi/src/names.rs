//! Names for the numbers libva and its drivers answer with. Any value may come back, so each
//! function has a fallback that shows the number itself.

use crate::ffi::{entrypoint, rt_format};

/// A `VAStatus`, by its name in `va.h`.
pub(crate) fn status(code: i32) -> String {
    let name = match code {
        0x00 => "VA_STATUS_SUCCESS",
        0x01 => "VA_STATUS_ERROR_OPERATION_FAILED",
        0x02 => "VA_STATUS_ERROR_ALLOCATION_FAILED",
        0x03 => "VA_STATUS_ERROR_INVALID_DISPLAY",
        0x04 => "VA_STATUS_ERROR_INVALID_CONFIG",
        0x05 => "VA_STATUS_ERROR_INVALID_CONTEXT",
        0x06 => "VA_STATUS_ERROR_INVALID_SURFACE",
        0x07 => "VA_STATUS_ERROR_INVALID_BUFFER",
        0x08 => "VA_STATUS_ERROR_INVALID_IMAGE",
        0x09 => "VA_STATUS_ERROR_INVALID_SUBPICTURE",
        0x0a => "VA_STATUS_ERROR_ATTR_NOT_SUPPORTED",
        0x0b => "VA_STATUS_ERROR_MAX_NUM_EXCEEDED",
        0x0c => "VA_STATUS_ERROR_UNSUPPORTED_PROFILE",
        0x0d => "VA_STATUS_ERROR_UNSUPPORTED_ENTRYPOINT",
        0x0e => "VA_STATUS_ERROR_UNSUPPORTED_RT_FORMAT",
        0x0f => "VA_STATUS_ERROR_UNSUPPORTED_BUFFERTYPE",
        0x10 => "VA_STATUS_ERROR_SURFACE_BUSY",
        0x11 => "VA_STATUS_ERROR_FLAG_NOT_SUPPORTED",
        0x12 => "VA_STATUS_ERROR_INVALID_PARAMETER",
        0x13 => "VA_STATUS_ERROR_RESOLUTION_NOT_SUPPORTED",
        0x14 => "VA_STATUS_ERROR_UNIMPLEMENTED",
        0x15 => "VA_STATUS_ERROR_SURFACE_IN_DISPLAYING",
        0x16 => "VA_STATUS_ERROR_INVALID_IMAGE_FORMAT",
        0x17 => "VA_STATUS_ERROR_DECODING_ERROR",
        0x18 => "VA_STATUS_ERROR_ENCODING_ERROR",
        0x19 => "VA_STATUS_ERROR_INVALID_VALUE",
        0x20 => "VA_STATUS_ERROR_UNSUPPORTED_FILTER",
        0x21 => "VA_STATUS_ERROR_INVALID_FILTER_CHAIN",
        0x22 => "VA_STATUS_ERROR_HW_BUSY",
        0x24 => "VA_STATUS_ERROR_UNSUPPORTED_MEMORY_TYPE",
        0x25 => "VA_STATUS_ERROR_NOT_ENOUGH_BUFFER",
        0x26 => "VA_STATUS_ERROR_TIMEDOUT",
        -1 => "VA_STATUS_ERROR_UNKNOWN",
        _ => return format!("VAStatus 0x{code:x}"),
    };
    name.to_owned()
}

/// A `VAProfile`, as a short name: the codec, then the profile.
pub(crate) fn profile(value: i32) -> String {
    let name = match value {
        -1 => "none",
        0 => "mpeg2-simple",
        1 => "mpeg2-main",
        2 => "mpeg4-simple",
        3 => "mpeg4-advanced-simple",
        4 => "mpeg4-main",
        5 => "h264-baseline",
        6 => "h264-main",
        7 => "h264-high",
        8 => "vc1-simple",
        9 => "vc1-main",
        10 => "vc1-advanced",
        11 => "h263-baseline",
        12 => "jpeg-baseline",
        13 => "h264-constrained-baseline",
        14 => "vp8",
        15 => "h264-multiview-high",
        16 => "h264-stereo-high",
        17 => "hevc-main",
        18 => "hevc-main-10",
        19 => "vp9-profile-0",
        20 => "vp9-profile-1",
        21 => "vp9-profile-2",
        22 => "vp9-profile-3",
        23 => "hevc-main-12",
        24 => "hevc-main-422-10",
        25 => "hevc-main-422-12",
        26 => "hevc-main-444",
        27 => "hevc-main-444-10",
        28 => "hevc-main-444-12",
        29 => "hevc-scc-main",
        30 => "hevc-scc-main-10",
        31 => "hevc-scc-main-444",
        32 => "av1-main",
        33 => "av1-high",
        34 => "hevc-scc-main-444-10",
        35 => "protected",
        36 => "h264-high-10",
        37 => "vvc-main-10",
        38 => "vvc-multilayer-main-10",
        39 => "av1-professional",
        40 => "h264-high-422",
        _ => return format!("profile-{value}"),
    };
    name.to_owned()
}

/// A `VAEntrypoint`, as what it does.
pub(crate) fn entrypoint(value: i32) -> String {
    let name = match value {
        entrypoint::VLD => "decode",
        2 => "izz",
        3 => "idct",
        4 => "motion-compensation",
        5 => "deblocking",
        entrypoint::ENC_SLICE => "encode",
        entrypoint::ENC_PICTURE => "encode-picture",
        entrypoint::ENC_SLICE_LP => "encode-low-power",
        entrypoint::VIDEO_PROC => "video-processing",
        11 => "fei",
        12 => "statistics",
        13 => "protected-tee",
        14 => "protected-content",
        _ => return format!("entrypoint-{value}"),
    };
    name.to_owned()
}

/// The picture formats a `VAConfigAttribRTFormat` value names, by the chroma format and bit depth
/// of each bit set, in the header's order; bits this build has no name for are left out.
pub(crate) fn rt_formats(value: u32) -> Vec<String> {
    const NAMES: [(u32, &str); 11] = [
        (rt_format::YUV420, "4:2:0"),
        (rt_format::YUV422, "4:2:2"),
        (rt_format::YUV444, "4:4:4"),
        (rt_format::YUV411, "4:1:1"),
        (rt_format::YUV400, "monochrome"),
        (rt_format::YUV420_10, "4:2:0 10-bit"),
        (rt_format::YUV422_10, "4:2:2 10-bit"),
        (rt_format::YUV444_10, "4:4:4 10-bit"),
        (rt_format::YUV420_12, "4:2:0 12-bit"),
        (rt_format::YUV422_12, "4:2:2 12-bit"),
        (rt_format::YUV444_12, "4:4:4 12-bit"),
    ];
    NAMES
        .iter()
        .filter(|(bit, _)| value & bit != 0)
        .map(|(_, name)| (*name).to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_known_values_and_shows_the_number_of_others() {
        assert_eq!(status(0x0c), "VA_STATUS_ERROR_UNSUPPORTED_PROFILE");
        assert_eq!(status(-1), "VA_STATUS_ERROR_UNKNOWN");
        assert_eq!(status(0x99), "VAStatus 0x99");
        assert_eq!(profile(7), "h264-high");
        assert_eq!(profile(32), "av1-main");
        assert_eq!(profile(41), "profile-41");
        assert_eq!(entrypoint(1), "decode");
        assert_eq!(entrypoint(9), "entrypoint-9");
        assert_eq!(rt_formats(0x101), ["4:2:0", "4:2:0 10-bit"]);
        assert_eq!(rt_formats(0x8000_0000), Vec::<String>::new());
    }
}
