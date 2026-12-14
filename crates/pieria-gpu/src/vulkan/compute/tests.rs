use pieria_core::Limits;

use super::standalone::{Processor, open, open_with};
use crate::Gpu;
use crate::decode::DecodeError;
use crate::picture::reference::{largest_difference, noise, over_one, run};
use crate::picture::{
    Colour, Filter, Layout, Light, Matrix, SDR_WHITE, Settings, Siting, Tiling, Transfer,
};

fn layout(size: [u32; 2], bit_depth: u8, full_range: bool) -> Layout {
    Layout {
        size,
        bit_depth,
        full_range,
        siting: Siting::Left,
    }
}

/// What [`against_the_cpu`] saw.
struct Seen {
    /// The largest difference from the CPU's maths, plane by plane.
    worst: [u16; 3],
    /// The share of samples more than one code value off.
    over_one: f64,
    /// How many devices ran the shader.
    devices: usize,
}

/// What one processor's pictures were: the largest difference from the CPU's maths plane by
/// plane, samples more than one code value off, and samples.
fn check_pictures(processor: &mut Processor<'_>, settings: &Settings) -> ([u16; 3], usize, usize) {
    let mut worst = [0u16; 3];
    let (mut off, mut samples) = (0, 0);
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
        off += over_one(&settings.output, &expected, &got);
        samples += got.len() / settings.output.sample_bytes() as usize;
        for (w, d) in worst.iter_mut().zip(difference) {
            *w = (*w).max(d);
        }
    }
    assert!(processor.shader_time().is_none_or(|t| t.as_nanos() > 0));
    (worst, off, samples)
}

/// Runs `settings` on every device that runs the shader, on a few noise pictures each, in
/// workgroups of the shape chosen for the device and again of the other shape, and says how
/// far the GPU's pictures were from the CPU's maths.
fn compare(gpu: &Gpu, settings: &Settings) -> Seen {
    let limits = Limits::default();
    let mut worst = [0u16; 3];
    let mut devices = 0;
    let (mut off, mut samples) = (0, 0);
    for index in 0..gpu.0.devices.len() {
        let vendor = gpu
            .0
            .devices
            .get(index)
            .map_or(0, |d| d.properties.vendor_id);
        let chosen = Tiling::for_vendor(vendor);
        let other = match chosen {
            Tiling::Square => Tiling::Rows,
            Tiling::Rows => Tiling::Square,
        };
        for tiling in [None, Some(other)] {
            let opened = match tiling {
                None => open(&gpu.0, Some(index), settings, &limits),
                Some(t) => {
                    let band = crate::picture::MID_TARGET;
                    open_with(&gpu.0, Some(index), settings, &limits, (band, t))
                }
            };
            let mut processor = match opened {
                Ok(p) => p,
                Err(DecodeError::Unsupported(_)) => continue,
                Err(e) => panic!("device {index}: {e}"),
            };
            if tiling.is_none() {
                devices += 1;
            }
            let (w, o, n) = check_pictures(&mut processor, settings);
            off += o;
            samples += n;
            for (a, b) in worst.iter_mut().zip(w) {
                *a = (*a).max(b);
            }
            let [width, height] = settings.output.size;
            let shape = tiling.unwrap_or(chosen);
            eprintln!(
                "{} ({shape:?}): to {width}x{height}, at most {w:?} off, {o} of {n} samples more than one",
                processor.name()
            );
        }
    }
    Seen {
        worst,
        over_one: off as f64 / samples.max(1) as f64,
        devices,
    }
}

/// As [`compare`], the largest difference and the devices.
fn against_the_cpu(gpu: &Gpu, settings: &Settings) -> ([u16; 3], usize) {
    let seen = compare(gpu, settings);
    (seen.worst, seen.devices)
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
        let gpu = crate::vulkan::shared_gpu();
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
                colour: Colour::Keep,
            };
            let (worst, devices) = against_the_cpu(gpu, &settings);
            assert!(devices > 0, "no device runs the shader");
            assert!(worst.iter().all(|&d| d <= 1), "{settings:?}: {worst:?}");
        }
        let same = layout([33, 7], 8, false);
        let copy = Settings {
            input: same,
            output: same,
            filter: Filter::Bilinear,
            colour: Colour::Keep,
        };
        assert_eq!(against_the_cpu(gpu, &copy).0, [0, 0, 0], "a copy");
    });
}

/// Needs a GPU, as [`converts_depth_and_range_as_the_cpu_does`] says. Shrinking, enlarging
/// and moving chroma to another siting, with each filter, at odd sizes too, must match the
/// CPU's maths within one code value.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn scales_as_the_cpu_does() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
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
                colour: Colour::Keep,
            };
            let (worst, devices) = against_the_cpu(gpu, &settings);
            assert!(devices > 0, "no device runs the shader");
            assert!(worst.iter().all(|&d| d <= 1), "{settings:?}: {worst:?}");
        }
    });
}

/// Needs a GPU, as [`converts_depth_and_range_as_the_cpu_does`] says. Changes of matrix and
/// HDR to SDR tone mapping, on noise pictures whose colours go far past every gamut, alone and
/// with scaling, must match the CPU's maths within one code value; tone-mapped pictures may
/// have one sample in 10,000 further off, by at most 16. Those are colours gamut mapping leaves
/// with a component at or near 0 in linear light, where BT.1886's 1 / 2.4 power is infinitely
/// steep: an error of 1e-6 there, a 32-bit float's rounding, moves the encoded component by
/// 0.003, most of a code value, and 1e-5 by two.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn converts_colours_as_the_cpu_does() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let hdr10 = Light {
            mastering_peak: Some(4000.0),
            mastering_black: Some(0.005),
            max_cll: Some(1500.0),
        };
        let tone_map = |transfer, light| Colour::ToneMap {
            transfer,
            light,
            target: SDR_WHITE,
        };
        let matrix = |from, to| Colour::Matrix { from, to };
        let cases = [
            (
                [352, 288],
                [352, 288],
                8,
                8,
                matrix(Matrix::Bt601, Matrix::Bt709),
            ),
            (
                [353, 289],
                [176, 144],
                8,
                10,
                matrix(Matrix::Bt709, Matrix::Bt601),
            ),
            (
                [1920, 1080],
                [1920, 1080],
                10,
                8,
                tone_map(Transfer::Pq, Light::default()),
            ),
            (
                [3840, 2160],
                [1920, 1080],
                10,
                8,
                tone_map(Transfer::Pq, hdr10),
            ),
            (
                [65, 33],
                [33, 17],
                10,
                8,
                tone_map(Transfer::Hlg, Light::default()),
            ),
            (
                [640, 360],
                [1280, 720],
                10,
                10,
                tone_map(Transfer::Pq, hdr10),
            ),
        ];
        for (from, to, in_bits, out_bits, colour) in cases {
            let settings = Settings {
                input: layout(from, in_bits, false),
                output: layout(to, out_bits, false),
                filter: Filter::Bicubic,
                colour,
            };
            let seen = compare(gpu, &settings);
            assert!(seen.devices > 0, "no device runs the shader");
            let worst = seen.worst;
            if let Colour::ToneMap { .. } = colour {
                assert!(seen.over_one <= 1e-4, "{settings:?}: {}", seen.over_one);
                assert!(worst.iter().all(|&d| d <= 16), "{settings:?}: {worst:?}");
            } else {
                assert!(worst.iter().all(|&d| d <= 1), "{settings:?}: {worst:?}");
            }
        }
    });
}

/// Needs a GPU, as [`converts_depth_and_range_as_the_cpu_does`] says.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn refuses_a_picture_of_another_size() {
    crate::vulkan::on_gpu_thread(|| {
        let limits = Limits::default();
        let gpu = crate::vulkan::shared_gpu();
        let same = layout([16, 16], 8, false);
        let settings = Settings {
            input: same,
            output: same,
            filter: Filter::Bicubic,
            colour: Colour::Keep,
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

/// Needs a GPU, as [`converts_depth_and_range_as_the_cpu_does`] says; run it with
/// `--nocapture` to see the numbers. Times the shader alone (timestamps around the dispatch)
/// on every device, over 30 pictures each: 4K to 1080p with tone mapping, and without.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn times_the_shader() {
    crate::vulkan::on_gpu_thread(|| {
        let limits = Limits::default();
        let gpu = crate::vulkan::shared_gpu();
        let pq = Colour::ToneMap {
            transfer: Transfer::Pq,
            light: Light::default(),
            target: SDR_WHITE,
        };
        let cases = [
            (
                "4K PQ to 1080p SDR, bicubic",
                [3840, 2160],
                [1920, 1080],
                Filter::Bicubic,
                pq,
            ),
            (
                "4K PQ to 1080p SDR, bilinear",
                [3840, 2160],
                [1920, 1080],
                Filter::Bilinear,
                pq,
            ),
            (
                "4K to 1080p, bicubic",
                [3840, 2160],
                [1920, 1080],
                Filter::Bicubic,
                Colour::Keep,
            ),
            (
                "1080p PQ to SDR",
                [1920, 1080],
                [1920, 1080],
                Filter::Bicubic,
                pq,
            ),
        ];
        for (name, from, to, filter, colour) in cases {
            let settings = Settings {
                input: layout(from, 10, false),
                output: layout(to, 8, false),
                filter,
                colour,
            };
            let picture = noise(&settings.input, 7);
            for index in 0..gpu.0.devices.len() {
                let Ok(mut processor) = open(&gpu.0, Some(index), &settings, &limits) else {
                    continue;
                };
                let mut sink = |_: &crate::decode::Frame<'_>| Ok(());
                for n in 0..30 {
                    processor.process(&picture, n, &mut sink).unwrap();
                }
                if let Some(time) = processor.shader_time() {
                    let fps = 30.0 / time.as_secs_f64();
                    eprintln!(
                        "{}: {name}: {fps:.0} pictures/s of shader time",
                        processor.name()
                    );
                }
            }
        }
    });
}

/// Needs a GPU, as [`converts_depth_and_range_as_the_cpu_does`] says. Pictures done in small
/// bands, in both workgroup shapes, must match the CPU's maths within one code value as the
/// whole picture does: no seam between bands may show. Colours kept and a change of matrix;
/// odd sizes; a last band shorter than the others; and one output chroma row a band.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn hides_the_seams_between_bands() {
    crate::vulkan::on_gpu_thread(|| {
        let limits = Limits::default();
        let gpu = crate::vulkan::shared_gpu();
        let matrix = Colour::Matrix {
            from: Matrix::Bt709,
            to: Matrix::Bt601,
        };
        let cases = [
            // 60 bands of 6 chroma rows; 32 of 17, the last of 13.
            (
                [1920, 1080],
                [1280, 720],
                Colour::Keep,
                Filter::Bicubic,
                256 << 10,
            ),
            (
                [3840, 2160],
                [1920, 1080],
                Colour::Keep,
                Filter::Bilinear,
                1 << 20,
            ),
            // 24 bands of 3; 13 of 3, the last of 2, to an odd height.
            ([353, 289], [176, 144], matrix, Filter::Bicubic, 64 << 10),
            ([801, 591], [101, 75], matrix, Filter::Bicubic, 128 << 10),
            // One chroma row a band: 11 enlarging, 144 to an odd height.
            ([33, 7], [100, 21], Colour::Keep, Filter::Bicubic, 1),
            ([352, 288], [352, 287], matrix, Filter::Bicubic, 1),
        ];
        let (mut runs, mut short) = (0, 0);
        for (from, to, colour, filter, band_bytes) in cases {
            let settings = Settings {
                input: layout(from, 10, false),
                output: layout(to, 8, false),
                filter,
                colour,
            };
            let bands = settings
                .plan_in_bands(&limits, band_bytes)
                .unwrap()
                .passes
                .bands;
            assert!(bands.len() > 2, "{from:?} to {to:?}: {} bands", bands.len());
            let rows = |b: Option<&crate::picture::Band>| b.map_or(0, |b| b.blocks[1]);
            short += usize::from(rows(bands.last()) < rows(bands.first()));
            for index in 0..gpu.0.devices.len() {
                for tiling in [Tiling::Square, Tiling::Rows] {
                    let shape = (band_bytes, tiling);
                    let mut processor =
                        match open_with(&gpu.0, Some(index), &settings, &limits, shape) {
                            Ok(p) => p,
                            Err(DecodeError::Unsupported(_)) => continue,
                            Err(e) => panic!("device {index}: {e}"),
                        };
                    runs += 1;
                    let (worst, off, samples) = check_pictures(&mut processor, &settings);
                    let (first, last) = (rows(bands.first()), rows(bands.last()));
                    eprintln!(
                        "{} ({tiling:?}): to {to:?} in {} bands ({first} rows, last {last}), at most {worst:?} off, {off} of {samples} samples more than one",
                        processor.name(),
                        bands.len()
                    );
                    assert!(
                        worst.iter().all(|&d| d <= 1),
                        "{settings:?} {tiling:?}: {worst:?}"
                    );
                }
            }
        }
        assert!(runs > 0, "no device runs the shader");
        assert_eq!(short, 2, "two cases end on a shorter band");
    });
}

/// A pipeline for `settings` with no Vulkan objects, for checking what it records.
fn unmade(settings: &Settings) -> super::Pipeline {
    super::Pipeline {
        made: Vec::new(),
        layout: ash::vk::PipelineLayout::null(),
        across: ash::vk::Pipeline::null(),
        pipeline: ash::vk::Pipeline::null(),
        set: ash::vk::DescriptorSet::null(),
        planes: [super::Plane::default(); 4],
        mid: ash::vk::Buffer::null(),
        tiling: crate::picture::Tiling::Square,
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
        colour: Colour::Keep,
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

#[test]
fn copies_a_decoded_picture_in_only_after_the_last_dispatch() {
    let same = layout([16, 16], 10, false);
    let pipeline = unmade(&Settings {
        input: same,
        output: same,
        filter: Filter::Bicubic,
        colour: Colour::Keep,
    });
    let source = super::record::Source {
        image: ash::vk::Image::null(),
        layer: 3,
        layout: ash::vk::ImageLayout::VIDEO_DECODE_DPB_KHR,
        offset: [0, 0],
    };
    let (before, after) = pipeline.picture_barriers(&source);
    assert_eq!(before.len(), 3, "the source's layer and two planes");
    assert_eq!(before[0].subresource_range.base_array_layer, 3);
    for b in &before[1..] {
        assert!(
            b.src_stage_mask
                .contains(ash::vk::PipelineStageFlags2::COMPUTE_SHADER),
            "a write after the shader's reads waits for them"
        );
    }
    assert!(after[0].new_layout == ash::vk::ImageLayout::VIDEO_DECODE_DPB_KHR);
}

#[test]
fn only_a_plan_that_keeps_pictures_skips_the_shader() {
    let keep = |input: Layout, output, colour| {
        unmade(&Settings {
            input,
            output,
            filter: Filter::Bicubic,
            colour,
        })
    };
    let eight = layout([16, 16], 8, false);
    assert!(keep(eight, eight, Colour::Keep).skips(false, false));
    let ten = layout([16, 16], 10, false);
    let kept = keep(ten, ten, Colour::Keep);
    assert!(
        !kept.skips(false, false),
        "10-bit samples may hold bits below their code values, which the shader clears"
    );
    assert!(kept.skips(false, true), "profile 5's pass clears them");
    assert!(
        !kept.skips(true, true),
        "bitmaps burned in need the output planes"
    );
    for other in [
        keep(ten, layout([8, 8], 10, false), Colour::Keep),
        keep(ten, layout([16, 16], 8, false), Colour::Keep),
        keep(ten, layout([16, 16], 10, true), Colour::Keep),
        keep(
            ten,
            Layout {
                siting: Siting::Center,
                ..ten
            },
            Colour::Keep,
        ),
        keep(
            ten,
            ten,
            Colour::ToneMap {
                transfer: Transfer::Pq,
                light: Light::default(),
                target: SDR_WHITE,
            },
        ),
    ] {
        assert!(!other.skips(false, true));
    }
}

/// Needs a GPU whose Vulkan driver runs compute shaders, as
/// [`converts_depth_and_range_as_the_cpu_does`] says. A picture kept as it is comes out as the
/// shader writes it: at 10 bits each sample's top ten bits with the six below cleared, whatever
/// those six held coming in (here every pattern of them); at 8 bits every byte as it was.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn keeps_pictures_as_the_shader_writes_them() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let limits = Limits::default();
        for bits in [10u8, 8] {
            let same = layout([67, 9], bits, false);
            let settings = Settings {
                input: same,
                output: same,
                filter: Filter::Bicubic,
                colour: Colour::Keep,
            };
            let mut processor = match open(&gpu.0, None, &settings, &limits) {
                Ok(p) => p,
                Err(DecodeError::Unsupported(why)) => panic!("no device runs the shader: {why}"),
                Err(e) => panic!("{e}"),
            };
            let samples = (67 * 9 + 2 * 34 * 5) as u32;
            let (input, want): (Vec<u8>, Vec<u8>) = if bits == 10 {
                let words: Vec<u16> = (0..samples)
                    .map(|i| (((i.wrapping_mul(2_654_435_761) >> 16) & !0x3F) | (i & 0x3F)) as u16)
                    .collect();
                (
                    words.iter().flat_map(|w| w.to_le_bytes()).collect(),
                    words
                        .iter()
                        .flat_map(|w| (w & !0x3F).to_le_bytes())
                        .collect(),
                )
            } else {
                let bytes: Vec<u8> = (0..samples)
                    .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
                    .collect();
                (bytes.clone(), bytes)
            };
            let mut got = Vec::new();
            let mut sink = |f: &crate::decode::Frame<'_>| {
                got = f.data.to_vec();
                Ok(())
            };
            processor.process(&input, 0, &mut sink).unwrap();
            assert!(got == want, "{bits} bits: not as the shader writes them");
        }
    });
}

#[test]
fn copies_in_after_the_last_copy_out_of_kept_pictures() {
    let same = layout([16, 16], 8, false);
    let wait = |output| {
        unmade(&Settings {
            input: same,
            output,
            filter: Filter::Bicubic,
            colour: Colour::Keep,
        })
        .inputs_to_copy()
        .iter()
        .all(|b| {
            b.src_stage_mask
                .contains(ash::vk::PipelineStageFlags2::COPY)
        })
    };
    assert!(
        wait(same),
        "kept pictures are copied out of the input planes"
    );
    assert!(
        !wait(layout([8, 8], 8, false)),
        "the shader reads them, nothing else"
    );
}
