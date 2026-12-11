use std::path::PathBuf;
use std::sync::Arc;

use pieria_core::Limits;
use pieria_headers::nal::annex_b;

use crate::Gpu;
use crate::decode::{DecodeError, Frame};
use crate::picture::burn::reference::composite;
use crate::picture::burn::{Bitmap, Coding, Overlays};
use crate::picture::reference::{largest_difference, noise};
use crate::picture::{
    Colour, Filter, Layout, Light, Matrix, Process, SDR_WHITE, Settings, Siting, Transfer,
};

mod hdr;

fn coding(matrix: Matrix, full_range: bool) -> Coding {
    Coding { matrix, full_range }
}

/// A simple generator, so the bitmaps are the same on every run.
struct Numbers(u32);

impl Numbers {
    fn next(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 % below
    }
}

/// A bitmap of premultiplied noise: every alpha, colours never above it.
fn noisy(numbers: &mut Numbers, x: i32, y: i32, width: u32, height: u32, alpha: u8) -> Bitmap {
    let pixels: Vec<u8> = (0..width * height)
        .flat_map(|_| {
            let a = numbers.next(256);
            let mut c = || numbers.next(a + 1) as u8;
            [c(), c(), c(), a as u8]
        })
        .collect();
    Bitmap {
        x,
        y,
        width,
        height,
        pixels: pixels.into(),
        alpha,
    }
}

/// Bitmaps for picture `n` of `size`: some kept from the last picture (the same pixels), some
/// new, overlapping, partly outside the picture, at odd places and sizes, one fading.
fn bitmaps(numbers: &mut Numbers, kept: &mut Vec<Bitmap>, n: u32, [w, h]: [u32; 2]) -> Vec<Bitmap> {
    let (w, h) = (w as i32, h as i32);
    if n.is_multiple_of(3) {
        kept.clear();
    }
    let mut shown = kept.clone();
    for _ in 0..3 {
        let x = numbers.next(w as u32 + 20) as i32 - 10;
        let y = numbers.next(h as u32 + 20) as i32 - 10;
        let bw = 1 + numbers.next((w as u32 / 2).max(1));
        let bh = 1 + numbers.next((h as u32 / 3).max(1));
        let fade = if numbers.next(2) == 0 {
            255
        } else {
            1 + numbers.next(254) as u8
        };
        shown.push(noisy(numbers, x, y, bw, bh, fade));
    }
    kept.clone_from(&shown);
    // The same pixels at another place and opacity, as a moved event would be.
    if let Some(first) = shown.first().cloned() {
        shown.push(Bitmap {
            x: first.x + 3,
            alpha: 128,
            ..first
        });
    }
    shown
}

/// Bitmaps given to a decoder for each picture, remembered for the check.
struct Given {
    numbers: Numbers,
    kept: Vec<Bitmap>,
    given: Arc<std::sync::Mutex<Vec<Vec<Bitmap>>>>,
}

impl Overlays for Given {
    fn bitmaps(&mut self, index: u64, size: [u32; 2]) -> Result<Vec<Bitmap>, DecodeError> {
        let shown = bitmaps(&mut self.numbers, &mut self.kept, index as u32, size);
        if let Ok(mut given) = self.given.lock() {
            given.push(shown.clone());
        }
        Ok(shown)
    }
}

/// The pictures a decoder put out, and the bitmaps it was given for each.
type Decoded = (Vec<Vec<u8>>, Vec<Vec<Bitmap>>);

fn test_file(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// The pictures an H.265 decoder on device `index` puts out of `name` with `process`, and the
/// bitmaps it was given for them, if `burn`.
fn decoded(gpu: &Gpu, index: usize, process: Process, burn: bool) -> Result<Decoded, DecodeError> {
    let limits = Limits::default();
    let data = std::fs::read(test_file("hevc-main10-176x144.h265")).unwrap();
    let mut out = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        out.push(frame.data.to_vec());
        Ok(())
    };
    let given = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut decoder = gpu.hevc_decoder(Some(index), &limits);
    decoder.set_process(Some(process))?;
    if burn {
        decoder.set_overlays(Some(Box::new(Given {
            numbers: Numbers(0x1234_5679),
            kept: Vec::new(),
            given: given.clone(),
        })));
    }
    for nal in annex_b(&data) {
        decoder.push(nal, &mut sink)?;
    }
    decoder.finish(&mut sink)?;
    let given = given.lock().map(|g| g.clone()).unwrap_or_default();
    Ok((out, given))
}

/// Needs a GPU whose Vulkan driver runs compute shaders, so CI skips it; run it as
/// `vulkan::compute`'s tests say. On every device that runs the shaders, bitmaps burned into
/// processed pictures from the host must match the CPU's maths of the composite, laid over the
/// same processed pictures, within one code value, at sizes odd and even, 8 and 10 bits, narrow
/// and full range. The bitmaps overlap, reach past the picture, fade, and come back on later
/// pictures, so the atlas keeps some and places others.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn burns_bitmaps_in_as_the_cpu_does() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let devices = from_the_host(gpu);
        assert!(devices > 0, "no device runs the shaders");
    });
}

/// Needs a GPU whose Vulkan driver decodes H.265 and runs compute shaders, as above. Pictures
/// an H.265 decoder tone-mapped on their way out, with bitmaps burned in there, must match the
/// CPU's maths of the composite over the same pictures decoded and tone-mapped without them.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265 and runs compute shaders"]
fn burns_bitmaps_into_pictures_on_their_way_out() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        assert!(
            on_the_way_out(gpu) > 0,
            "no device decodes and runs the shaders"
        );
    });
}

/// The host's pictures through the shaders, with and without bitmaps; the number of devices
/// that ran them.
fn from_the_host(gpu: &Gpu) -> usize {
    let limits = Limits::default();
    let cases = [
        // The output's range, then the colours' coding: the same range, or the other.
        ([64, 48], [64, 48], 8, false, coding(Matrix::Bt709, false)),
        ([97, 55], [33, 21], 10, false, coding(Matrix::Bt601, true)),
        (
            [352, 288],
            [1280, 720],
            10,
            true,
            coding(Matrix::Bt2020, true),
        ),
        ([5, 3], [3, 1], 8, true, coding(Matrix::Bt709, false)),
    ];
    let mut devices = 0;
    for index in 0..gpu.0.devices.len() {
        let mut ran = false;
        for (from, to, bits, full_range, coding) in cases {
            let layout = |size, bit_depth| Layout {
                size,
                bit_depth,
                full_range,
                siting: Siting::Left,
            };
            let settings = Settings {
                input: layout(from, 8),
                output: layout(to, bits),
                filter: Filter::Bicubic,
                colour: Colour::Keep,
            };
            // One processor burns bitmaps in, the other doesn't, so the first's atlas keeps
            // what shows from one picture to the next.
            let open = || match gpu.picture_processor(Some(index), &settings, &limits) {
                Ok(p) => Some(p),
                Err(DecodeError::Unsupported(_)) => None,
                Err(e) => panic!("device {index}: {e}"),
            };
            let (Some(mut burning), Some(mut plain)) = (open(), open()) else {
                continue;
            };
            ran = true;
            burning.set_burn_in(Some(coding)).unwrap();
            let (mut numbers, mut kept) = (Numbers(0x2545_F491), Vec::new());
            for n in 0..6 {
                let picture = noise(&settings.input, n);
                let shown = bitmaps(&mut numbers, &mut kept, n, to);
                let plain = take(&mut plain, &picture, &[]);
                let burned = take(&mut burning, &picture, &shown);
                let expected = composite(&settings.output, coding, &plain, &shown);
                let worst = largest_difference(&settings.output, &expected, &burned);
                eprintln!(
                    "{}: {to:?} picture {n}: at most {worst:?} off",
                    burning.device_name()
                );
                assert!(worst.iter().all(|&d| d <= 1), "{to:?} {n}: {worst:?}");
            }
        }
        devices += usize::from(ran);
    }
    devices
}

/// What `processor` makes of `picture` with `bitmaps` burned in.
fn take(
    processor: &mut crate::PictureProcessor<'_>,
    picture: &[u8],
    bitmaps: &[Bitmap],
) -> Vec<u8> {
    let mut got = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        got = frame.data.to_vec();
        Ok(())
    };
    processor
        .process_with(picture, 0, bitmaps, &mut sink)
        .unwrap();
    got
}

/// An H.265 Main 10 stream decoded on every device that decodes it, tone-mapped and shrunk to
/// an odd size, with bitmaps burned in on the way out and without; the number of devices.
fn on_the_way_out(gpu: &Gpu) -> usize {
    let mut devices = 0;
    let process = Process {
        size: Some([97, 55]),
        bit_depth: Some(8),
        filter: Filter::Bicubic,
        colour: Colour::ToneMap {
            transfer: Transfer::Pq,
            light: Light::default(),
            target: SDR_WHITE,
        },
        burn_in: Some(coding(Matrix::Bt709, false)),
        ..Process::default()
    };
    let output = process.settings([176, 144], 10).output;
    for index in 0..gpu.0.devices.len() {
        let plain = Process {
            burn_in: None,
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
            let want = composite(&output, coding(Matrix::Bt709, false), plain, shown);
            let worst = largest_difference(&output, &want, picture);
            assert!(
                worst.iter().all(|&d| d <= 1),
                "device {index} picture {n}: {worst:?}"
            );
        }
        eprintln!(
            "device {index}: {} pictures burned in on their way out",
            got.len()
        );
        devices += 1;
    }
    devices
}

#[test]
fn refuses_buffers_past_the_devices_storage_range() {
    use crate::picture::burn::Atlas;
    let mut atlas = Atlas::new(&Limits::default());
    let pixels: Arc<[u8]> = vec![255u8; 1000 * 100 * 4].into();
    let bitmap = Bitmap {
        x: 0,
        y: 0,
        width: 1000,
        height: 100,
        pixels,
        alpha: 255,
    };
    let packed = atlas.pack(&[bitmap], [1920, 1080]).unwrap().unwrap();
    // The atlas holds 100,000 pixels, 400,000 bytes; its data rounds up to 64 KiB.
    assert_eq!(super::room(&packed, 1 << 27).unwrap(), [400_000, 1 << 16]);
    // 2^16 is the least maxStorageBufferRange a device may have; this atlas passes it.
    assert!(matches!(
        super::room(&packed, 1 << 16),
        Err(DecodeError::Unsupported(_))
    ));
}
