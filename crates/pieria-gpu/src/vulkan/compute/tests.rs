use pieria_core::Limits;

use super::standalone::open;
use crate::Gpu;
use crate::decode::DecodeError;
use crate::picture::reference::{largest_difference, noise, run};
use crate::picture::{Filter, Layout, Settings, Siting};

fn layout(size: [u32; 2], bit_depth: u8, full_range: bool) -> Layout {
    Layout {
        size,
        bit_depth,
        full_range,
        siting: Siting::Left,
    }
}

/// Runs `settings` on every device that runs the shader, on a few noise pictures each, and
/// returns the largest difference from the CPU's maths seen, plane by plane, and how many
/// devices ran it.
fn against_the_cpu(gpu: &Gpu, settings: &Settings) -> ([u16; 3], usize) {
    let limits = Limits::default();
    let mut worst = [0u16; 3];
    let mut devices = 0;
    for index in 0..gpu.0.devices.len() {
        let mut processor = match open(&gpu.0, Some(index), settings, &limits) {
            Ok(p) => p,
            Err(DecodeError::Unsupported(_)) => continue,
            Err(e) => panic!("device {index}: {e}"),
        };
        devices += 1;
        for seed in 0..3 {
            let picture = noise(&settings.input, seed);
            let expected = run(settings, &picture);
            let mut got = Vec::new();
            let mut sink = |frame: &crate::decode::Frame<'_>| {
                assert_eq!(frame.size, settings.output.size);
                assert_eq!(frame.order, seed as i32);
                got = frame.data.to_vec();
                Ok(())
            };
            processor.process(&picture, seed as i32, &mut sink).unwrap();
            assert_eq!(got.len(), expected.len());
            let difference = largest_difference(&settings.output, &expected, &got);
            for (w, d) in worst.iter_mut().zip(difference) {
                *w = (*w).max(d);
            }
        }
        assert!(processor.shader_time().is_none_or(|t| t.as_nanos() > 0));
    }
    (worst, devices)
}

/// Needs a GPU whose Vulkan driver runs compute shaders, so CI skips it. Run it on such a
/// machine with `cargo test -p pieria-gpu -- --ignored --test-threads=1`, or build the tests
/// with `cargo test --no-run` and run the binary there with those flags. Every device that
/// runs the shader must match the CPU's maths within one code value, rounding being the one
/// place 32-bit floats on the GPU and 64-bit ones on the CPU part, at sizes odd and even, and
/// copying 8 bits to 8 bits in the same range must give back every sample exactly. One Vulkan
/// instance serves every case, as NVIDIA's driver lists its GPU in a process's first 18 only.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn converts_depth_and_range_as_the_cpu_does() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = Gpu::open(&Limits::default()).unwrap();
        let cases = [
            ([1, 1], 8, false, 10, false),
            ([3, 5], 10, false, 8, false),
            ([64, 64], 8, false, 8, true),
            ([1921, 17], 10, true, 10, false),
            ([352, 288], 10, false, 10, false),
        ];
        for (size, in_bits, in_full, out_bits, out_full) in cases {
            let settings = Settings {
                input: layout(size, in_bits, in_full),
                output: layout(size, out_bits, out_full),
                filter: Filter::Bicubic,
            };
            let (worst, devices) = against_the_cpu(&gpu, &settings);
            assert!(devices > 0, "no device runs the shader");
            assert!(worst.iter().all(|&d| d <= 1), "{settings:?}: {worst:?}");
        }
        let same = layout([33, 7], 8, false);
        let copy = Settings {
            input: same,
            output: same,
            filter: Filter::Bilinear,
        };
        assert_eq!(against_the_cpu(&gpu, &copy).0, [0, 0, 0], "a copy");
    });
}

/// Needs a GPU, as [`converts_depth_and_range_as_the_cpu_does`] says. Shrinking, enlarging
/// and moving chroma to another siting, with each filter, at odd sizes too, must match the
/// CPU's maths within one code value.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn scales_as_the_cpu_does() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = Gpu::open(&Limits::default()).unwrap();
        let cases = [
            (
                [1920, 1080],
                [1280, 720],
                10,
                8,
                Filter::Bicubic,
                Siting::Left,
                Siting::Left,
            ),
            (
                [3840, 2160],
                [1920, 1080],
                10,
                10,
                Filter::Bilinear,
                Siting::TopLeft,
                Siting::Left,
            ),
            (
                [64, 48],
                [17, 13],
                8,
                8,
                Filter::Bilinear,
                Siting::Left,
                Siting::Center,
            ),
            (
                [33, 7],
                [100, 21],
                8,
                10,
                Filter::Bicubic,
                Siting::Center,
                Siting::Left,
            ),
            (
                [801, 601],
                [101, 76],
                8,
                8,
                Filter::Bicubic,
                Siting::Left,
                Siting::Left,
            ),
            (
                [352, 288],
                [352, 288],
                10,
                10,
                Filter::Bicubic,
                Siting::Left,
                Siting::TopLeft,
            ),
            (
                [1, 1],
                [5, 3],
                8,
                8,
                Filter::Bicubic,
                Siting::Bottom,
                Siting::Top,
            ),
        ];
        for (from, to, in_bits, out_bits, filter, in_siting, out_siting) in cases {
            let settings = Settings {
                input: Layout {
                    siting: in_siting,
                    ..layout(from, in_bits, false)
                },
                output: Layout {
                    siting: out_siting,
                    ..layout(to, out_bits, false)
                },
                filter,
            };
            let (worst, devices) = against_the_cpu(&gpu, &settings);
            assert!(devices > 0, "no device runs the shader");
            assert!(worst.iter().all(|&d| d <= 1), "{settings:?}: {worst:?}");
        }
    });
}

/// Needs a GPU, as [`converts_depth_and_range_as_the_cpu_does`] says.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn refuses_a_picture_of_another_size() {
    crate::vulkan::on_gpu_thread(|| {
        let limits = Limits::default();
        let gpu = Gpu::open(&limits).unwrap();
        let same = layout([16, 16], 8, false);
        let settings = Settings {
            input: same,
            output: same,
            filter: Filter::Bicubic,
        };
        let mut processor = gpu.picture_processor(None, &settings, &limits).unwrap();
        assert!(!processor.device_name().is_empty());
        let mut sink = |_: &crate::decode::Frame<'_>| Ok(());
        assert!(matches!(
            processor.process(&[0; 10], 0, &mut sink),
            Err(DecodeError::Unsupported(_))
        ));
        assert!(matches!(
            gpu.picture_processor(Some(1_000), &settings, &limits),
            Err(DecodeError::Unsupported(_))
        ));
    });
}

/// A pipeline for `settings` with no Vulkan objects, for checking what it records.
fn unmade(settings: &Settings) -> super::Pipeline {
    super::Pipeline {
        made: Vec::new(),
        layout: ash::vk::PipelineLayout::null(),
        pipeline: ash::vk::Pipeline::null(),
        set: ash::vk::DescriptorSet::null(),
        planes: [super::Plane::default(); 4],
        plan: settings.plan(&Limits::default()).unwrap(),
    }
}

#[test]
fn copies_in_only_after_the_last_dispatch_has_read_the_planes() {
    let same = layout([16, 16], 8, false);
    let pipeline = unmade(&Settings {
        input: same,
        output: same,
        filter: Filter::Bicubic,
    });
    let barriers = pipeline.inputs_to_copy();
    assert_eq!(barriers.len(), 2, "luma and chroma");
    for b in barriers {
        assert!(
            b.src_stage_mask
                .contains(ash::vk::PipelineStageFlags2::COMPUTE_SHADER),
            "a write after the shader's reads waits for them"
        );
        assert!(b.new_layout == ash::vk::ImageLayout::TRANSFER_DST_OPTIMAL);
    }
}
