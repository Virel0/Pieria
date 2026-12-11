//! The composite on PQ and HLG pictures, against the CPU's maths.

use super::*;
use crate::picture::burn::reference::composite_onto;

/// Needs a GPU whose Vulkan driver runs compute shaders, as `burns_bitmaps_in_as_the_cpu_does`
/// does. On every device that runs the shaders, bitmaps burned into PQ and HLG pictures (their
/// white placed at 203 cd/m2) must match the CPU's maths within one code value, at sizes odd
/// and even, 8 and 10 bits, narrow and full range, with scripts' codings that leave colours as
/// they are and that move them.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn burns_bitmaps_into_hdr_pictures_as_the_cpu_does() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        assert!(hdr_from_the_host(gpu) > 0, "no device runs the shaders");
    });
}

/// Needs a GPU whose Vulkan driver decodes H.265 and runs compute shaders. Pictures an H.265
/// decoder put out as PQ, with bitmaps burned in on the way out, must match the CPU's maths
/// over the same pictures decoded without them.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265 and runs compute shaders"]
fn burns_bitmaps_into_hdr_pictures_on_their_way_out() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        assert!(
            hdr_on_the_way_out(gpu) > 0,
            "no device decodes and runs the shaders"
        );
    });
}

/// The host's pictures through the shaders onto PQ and HLG output, with and without bitmaps;
/// the number of devices that ran them.
fn hdr_from_the_host(gpu: &Gpu) -> usize {
    let limits = Limits::default();
    let cases = [
        // The output's size, depth and range, its transfer, then the script's coding.
        (
            [64, 48],
            10,
            false,
            Transfer::Pq,
            coding(Matrix::Bt601, false),
        ),
        (
            [33, 21],
            10,
            true,
            Transfer::Hlg,
            coding(Matrix::Bt709, true),
        ),
        (
            [1280, 720],
            10,
            false,
            Transfer::Hlg,
            coding(Matrix::Bt709, false),
        ),
        (
            [97, 55],
            10,
            true,
            Transfer::Pq,
            coding(Matrix::Bt709, false),
        ),
        ([3, 1], 8, false, Transfer::Pq, coding(Matrix::Bt601, true)),
    ];
    let mut devices = 0;
    for index in 0..gpu.0.devices.len() {
        let mut ran = false;
        for (to, bits, full_range, transfer, coding) in cases {
            let layout = |size, bit_depth| Layout {
                size,
                bit_depth,
                full_range,
                siting: Siting::Left,
            };
            let settings = Settings {
                input: layout([352, 288], 10),
                output: layout(to, bits),
                filter: Filter::Bicubic,
                colour: Colour::Keep,
            };
            let open = || match gpu.picture_processor(Some(index), &settings, &limits) {
                Ok(p) => Some(p),
                Err(DecodeError::Unsupported(_)) => None,
                Err(e) => panic!("device {index}: {e}"),
            };
            let (Some(mut burning), Some(mut plain)) = (open(), open()) else {
                continue;
            };
            ran = true;
            burning
                .set_burn_in_hdr(Some(coding), Some(transfer))
                .unwrap();
            let (mut numbers, mut kept) = (Numbers(0x2545_F491), Vec::new());
            for n in 0..6 {
                let picture = noise(&settings.input, n);
                let shown = bitmaps(&mut numbers, &mut kept, n, to);
                let plain = take(&mut plain, &picture, &[]);
                let burned = take(&mut burning, &picture, &shown);
                let expected =
                    composite_onto(&settings.output, coding, Some(transfer), &plain, &shown);
                let worst = largest_difference(&settings.output, &expected, &burned);
                eprintln!(
                    "{}: {transfer:?} {to:?} picture {n}: at most {worst:?} off",
                    burning.device_name()
                );
                assert!(worst.iter().all(|&d| d <= 1), "{to:?} {n}: {worst:?}");
            }
        }
        devices += usize::from(ran);
    }
    devices
}

/// The H.265 Main 10 stream decoded on every device that decodes it, shrunk to an odd size
/// and put out as PQ, with bitmaps burned in on the way out and without; the number of
/// devices.
fn hdr_on_the_way_out(gpu: &Gpu) -> usize {
    let mut devices = 0;
    let script = coding(Matrix::Bt709, false);
    let process = Process {
        size: Some([97, 55]),
        filter: Filter::Bicubic,
        burn_in: Some(script),
        burn_in_hdr: Some(Transfer::Pq),
        ..Process::default()
    };
    let output = process.settings([176, 144], 10).output;
    for index in 0..gpu.0.devices.len() {
        let plain = Process {
            burn_in: None,
            burn_in_hdr: None,
            ..process
        };
        let Ok((expected, _)) = decoded(gpu, index, plain, false) else {
            continue;
        };
        let (got, given) = match decoded(gpu, index, process, true) {
            Ok(got) => got,
            Err(DecodeError::Unsupported(_)) => continue,
            Err(e) => panic!("device {index}: {e}"),
        };
        assert_eq!(got.len(), expected.len());
        assert_eq!(given.len(), got.len(), "bitmaps asked for each picture");
        for (n, ((picture, plain), shown)) in got.iter().zip(&expected).zip(&given).enumerate() {
            let want = composite_onto(&output, script, Some(Transfer::Pq), plain, shown);
            let worst = largest_difference(&output, &want, picture);
            assert!(
                worst.iter().all(|&d| d <= 1),
                "device {index} picture {n}: {worst:?}"
            );
        }
        eprintln!(
            "device {index}: {} PQ pictures burned in on their way out",
            got.len()
        );
        devices += 1;
    }
    devices
}
