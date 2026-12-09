use pieria_core::Limits;

use super::open;
use crate::Gpu;
use crate::decode::{DecodeError, Format};

/// Run on a machine whose GPU decodes H.264 through Vulkan Video, with
/// `cargo test -p pieria-gpu -- --ignored`, or build the tests for that machine with
/// `cargo test --no-run` and run the binary there with `--ignored`. It checks only what holds
/// on any such machine.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.264"]
fn opens_a_session_for_a_1080p_stream() {
    let gpu = Gpu::open(&Limits::default()).unwrap();
    let format = Format {
        profile_idc: 100,
        level_idc: 40,
        coded_extent: [1920, 1088],
        crop: [0, 0, 1920, 1080],
        interlaced: false,
        slots: 5,
        references: 4,
    };
    let session = open(&gpu.0, None, &format).unwrap();
    assert!(!session.name.is_empty());
    let [width, height] = session.caps.extent;
    assert!(width >= 1920 && height >= 1088);
    assert_eq!(session.dpb_views.len(), 5);
    let huge = Format {
        coded_extent: [16_384, 16_384],
        ..format
    };
    assert!(matches!(
        open(&gpu.0, None, &huge),
        Err(DecodeError::Unsupported(_))
    ));
    assert!(matches!(
        open(&gpu.0, Some(1_000), &format),
        Err(DecodeError::Unsupported(_))
    ));
}
