use pieria_core::Limits;

use super::open;
use crate::decode::DecodeError;
use crate::picture::burn::Coding;
use crate::picture::{Colour, Filter, Layout, Matrix, Settings, Siting};

/// Needs a GPU whose Vulkan driver runs compute shaders, as `vulkan::compute`'s tests say.
/// After a failure (a picture that timed out may still be running), changing the burn-in is
/// refused and the composite's objects are kept, as the GPU may still use them.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn keeps_the_composite_after_a_failure() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let layout = Layout {
            size: [16, 16],
            bit_depth: 8,
            full_range: false,
            siting: Siting::Left,
        };
        let settings = Settings {
            input: layout,
            output: layout,
            filter: Filter::Bicubic,
            colour: Colour::Keep,
        };
        let mut processor = match open(&gpu.0, None, &settings, &Limits::default()) {
            Ok(p) => p,
            Err(DecodeError::Unsupported(why)) => panic!("no device runs the shaders: {why}"),
            Err(e) => panic!("{e}"),
        };
        let coding = Coding {
            matrix: Matrix::Bt709,
            full_range: false,
        };
        processor.set_burn_in(Some(coding)).unwrap();
        processor.broken = true;
        assert!(processor.set_burn_in(None).is_err());
        assert!(processor.overlay.is_some(), "kept for the GPU");
    });
}
