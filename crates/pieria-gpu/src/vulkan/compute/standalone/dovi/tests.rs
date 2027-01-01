use pieria_core::Limits;
use pieria_dolby_vision::{Composer, Picture, compose, to_hdr10};

use super::super::open;
use crate::decode::{DecodeError, Frame};
use crate::picture::dovi::tests::{Rng, fixture, frame, narrow_noise, sequence, step};
use crate::picture::{Colour, Filter, Layout, Settings, Siting};

/// `picture` as P010 bytes.
fn p010(picture: &Picture) -> Vec<u8> {
    let [y, cb, cr] = &picture.planes;
    let chroma = cb.iter().zip(cr).flat_map(|(b, r)| [*b, *r]);
    y.iter()
        .copied()
        .chain(chroma)
        .flat_map(|s| (s << 6).to_le_bytes())
        .collect()
}

/// P010 bytes as a picture of `size`.
fn planes(data: &[u8], size: [u32; 2]) -> [Vec<u16>; 3] {
    let samples: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b) >> 6)
        .collect();
    let luma = (size[0] * size[1]) as usize;
    let (y, chroma) = samples.split_at(luma);
    [
        y.to_vec(),
        chroma.iter().step_by(2).copied().collect(),
        chroma.iter().skip(1).step_by(2).copied().collect(),
    ]
}

/// Needs a GPU whose Vulkan driver runs compute shaders, as `vulkan::compute`'s tests say. On
/// an odd-sized base layer of random codes, with random RPUs (every denominator, pivots,
/// polynomials and regressions of each order), the pass and the picture shader keeping the
/// picture must give what the CPU reference does, within one code value but for one sample in
/// 10,000 (and never more than 16), as the decoder's tests allow; turned off, the picture goes
/// through unchanged.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn the_pass_matches_the_cpu_reference() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let size = [37, 23];
        let layout = Layout {
            size,
            bit_depth: 10,
            full_range: false,
            siting: Siting::Left,
        };
        let settings = Settings {
            input: layout,
            output: layout,
            filter: Filter::Bicubic,
            colour: Colour::Keep,
        };
        let limits = Limits::default();
        let mut processor = match open(&gpu.0, None, &settings, &limits) {
            Ok(p) => p,
            Err(DecodeError::Unsupported(why)) => panic!("no device runs the shaders: {why}"),
            Err(e) => panic!("{e}"),
        };
        let mut rng = Rng(0x2545_F491_4F6C_DD1D);
        let [cw, ch] = size.map(|s| s.div_ceil(2) as usize);
        let (mut rpus, mut worst, mut off, mut samples) = (0, [0u16; 3], 0, 0);
        while rpus < 40 {
            let denom = (rng.below(33)) as u8;
            let Ok(composer) = Composer::new(&sequence(denom, 12), &frame(&mut rng, denom)) else {
                continue;
            };
            rpus += 1;
            let step = step(composer);
            let mut code = |n: usize| (0..n).map(|_| rng.below(1024) as u16).collect::<Vec<_>>();
            let bl = Picture {
                size,
                planes: [code(37 * 23), code(cw * ch), code(cw * ch)],
            };
            let ipt = compose(&step.composer, &bl, &limits).unwrap();
            let want = to_hdr10(&step.conversion, &ipt, &limits).unwrap();
            processor.set_reshaped(Some(&step)).unwrap();
            let mut got = Vec::new();
            let mut sink = |f: &Frame<'_>| {
                got = f.data.to_vec();
                Ok(())
            };
            processor.process(&p010(&bl), 0, &mut sink).unwrap();
            for ((w, a), b) in worst.iter_mut().zip(&want.planes).zip(planes(&got, size)) {
                for (x, y) in a.iter().zip(&b) {
                    *w = (*w).max(x.abs_diff(*y));
                    off += usize::from(x.abs_diff(*y) > 1);
                    samples += 1;
                }
            }
            if rpus == 40 {
                processor.set_reshaped(None).unwrap();
                let input = p010(&bl);
                let mut plain = Vec::new();
                let mut sink = |f: &Frame<'_>| {
                    plain = f.data.to_vec();
                    Ok(())
                };
                processor.process(&input, 1, &mut sink).unwrap();
                assert_eq!(
                    plain, input,
                    "the pass turned off leaves the picture as it was"
                );
            }
        }
        let name = processor.name();
        eprintln!("{name}: 40 RPUs, largest differences {worst:?}, {off} of {samples} over one");
        assert!(worst.iter().all(|&d| d <= 16), "{worst:?}");
        assert!(off * 10_000 <= samples, "{off} of {samples}");
    });
}

/// Needs a GPU whose Vulkan driver runs compute shaders. Random narrow-range Y'CbCr, as any base
/// layer may hold, through the strong fixture with a real stream's matrices, so many colours land
/// far past BT.2020's edge, where ST 2084's inverse is steepest: within one code value of the CPU
/// reference but for one sample in 10,000, and never more than 16 off, in luma and in chroma
/// each, as the picture shader's tone mapping is held to.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn converts_any_base_layer_as_the_cpu_reference_does() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let size = [512, 512];
        let layout = Layout {
            size,
            bit_depth: 10,
            full_range: false,
            siting: Siting::Left,
        };
        let settings = Settings {
            input: layout,
            output: layout,
            filter: Filter::Bicubic,
            colour: Colour::Keep,
        };
        let limits = Limits::default();
        let mut processor = match open(&gpu.0, None, &settings, &limits) {
            Ok(p) => p,
            Err(DecodeError::Unsupported(why)) => panic!("no device runs the shaders: {why}"),
            Err(e) => panic!("{e}"),
        };
        let mut rng = Rng(0xD1B5_4A32_D192_ED03);
        let mut seen = [(0usize, 0u16, 0usize); 3];
        for tag in 0..8 {
            let step = fixture(tag, true);
            let bl = narrow_noise(&mut rng, size);
            let ipt = compose(&step.composer, &bl, &limits).unwrap();
            let want = to_hdr10(&step.conversion, &ipt, &limits).unwrap();
            processor.set_reshaped(Some(&step)).unwrap();
            let mut got = Vec::new();
            let mut sink = |f: &Frame<'_>| {
                got = f.data.to_vec();
                Ok(())
            };
            processor.process(&p010(&bl), 0, &mut sink).unwrap();
            for ((s, a), b) in seen.iter_mut().zip(&want.planes).zip(planes(&got, size)) {
                for (x, y) in a.iter().zip(&b) {
                    let d = x.abs_diff(*y);
                    *s = (s.0 + usize::from(d > 1), s.1.max(d), s.2 + 1);
                }
            }
        }
        let name = processor.name();
        for (plane, (off, worst, n)) in ["Y", "Cb", "Cr"].iter().zip(seen) {
            eprintln!("{name}: {plane} {off} of {n} more than one off, worst {worst}");
            assert!(worst <= 16, "{plane}: worst {worst}");
            assert!(off * 10_000 <= n, "{plane}: {off} of {n}");
        }
    });
}

/// Needs a GPU whose Vulkan driver runs compute shaders. The steep conversions the second stage
/// queues for the third give the same codes as converting them in place: random narrow-range
/// Y'CbCr through the strong fixture (many steep conversions) comes out byte for byte the same
/// with the queue's usual room, with room for a few hundred (the rest converted in place), and
/// with none. Each picture has more steep conversions than those few hundred, and, with the
/// usual room, enough to fill the third stage's first two chunks (16,384 each) and reach a
/// third, so dispatches after the first are checked too.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn queued_and_in_place_conversions_agree() {
    use crate::vulkan::compute::dovi::hooks::ROOM;

    /// Puts the queue's room back, even where the test fails.
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            ROOM.set(None);
        }
    }

    crate::vulkan::on_gpu_thread(|| {
        let _reset = Reset;
        let gpu = crate::vulkan::shared_gpu();
        let size = [1536, 1024];
        let layout = Layout {
            size,
            bit_depth: 10,
            full_range: false,
            siting: Siting::Left,
        };
        let settings = Settings {
            input: layout,
            output: layout,
            filter: Filter::Bicubic,
            colour: Colour::Keep,
        };
        let limits = Limits::default();
        let (mut outputs, mut steep) = (Vec::new(), Vec::new());
        for room in [None, Some(300), Some(0)] {
            ROOM.set(room);
            let mut processor = match open(&gpu.0, None, &settings, &limits) {
                Ok(p) => p,
                Err(DecodeError::Unsupported(why)) => panic!("no device runs the shaders: {why}"),
                Err(e) => panic!("{e}"),
            };
            let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
            let (mut got, mut found) = (Vec::new(), u32::MAX);
            for tag in 0..3i32 {
                let step = fixture(tag as u64, true);
                let bl = narrow_noise(&mut rng, size);
                processor.set_reshaped(Some(&step)).unwrap();
                let mut sink = |f: &Frame<'_>| {
                    got.extend_from_slice(f.data);
                    Ok(())
                };
                processor.process(&p010(&bl), tag, &mut sink).unwrap();
                found = found.min(processor.steep());
            }
            outputs.push(got);
            steep.push(found);
        }
        eprintln!("fewest steep conversions in a picture, with each room: {steep:?}");
        assert!(steep.iter().all(|&n| n > 2 * 16_384), "{steep:?}");
        assert!(!outputs[0].is_empty());
        assert!(
            outputs[0] == outputs[1],
            "a queue too small for every steep conversion"
        );
        assert!(outputs[0] == outputs[2], "no queue at all");
    });
}

/// Needs a GPU whose Vulkan driver runs compute shaders. Pictures on the GPU at once each keep their
/// own RPU: queued a few at a time, each with another one, they come out as processed one by one.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn pictures_queued_together_keep_their_own_rpus() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let size = [256, 128];
        let layout = Layout {
            size,
            bit_depth: 10,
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
        let bl = p010(&narrow_noise(&mut Rng(0x2545_F491_4F6C_DD1D), size));
        // The same picture each time, which only its RPU tells apart.
        let steps: Vec<_> = (0..8).map(|n| fixture(n, n % 2 == 0)).collect();
        let (mut alone, mut together) = (Vec::new(), Vec::new());
        for step in &steps {
            processor.set_reshaped(Some(step)).unwrap();
            let mut sink = |f: &Frame<'_>| {
                alone.push(f.data.to_vec());
                Ok(())
            };
            processor.process(&bl, 0, &mut sink).unwrap();
        }
        let mut sink = |f: &Frame<'_>| {
            together.push(f.data.to_vec());
            Ok(())
        };
        for (order, step) in (0..).zip(&steps) {
            processor.set_reshaped(Some(step)).unwrap();
            let picture = Frame {
                size,
                data: &bl,
                order,
                tag: None,
            };
            processor.queue(&picture, &[], &mut sink).unwrap();
        }
        processor.finish(&mut sink).unwrap();
        assert!(alone[0] != alone[1], "the RPUs make no difference");
        assert!(alone == together);
    });
}
