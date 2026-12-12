use std::cell::RefCell;
use std::rc::Rc;

use pieria_core::Limits;
use pieria_dolby_vision::{Picture, Step, compose, to_hdr10};
use pieria_headers::nal::annex_b;

use crate::decode::{DecodeError, Frame};
use crate::picture::Process;
use crate::picture::dovi::Reshaping;
use crate::picture::dovi::tests::fixture;

/// Gives each picture its access unit's RPU, noting the tags asked for, in output order.
struct Recorder(Rc<RefCell<Vec<Option<u64>>>>);

impl Reshaping for Recorder {
    fn step(&mut self, tag: Option<u64>) -> Result<Step, DecodeError> {
        self.0.borrow_mut().push(tag);
        Ok(fixture(tag.unwrap_or(0), false))
    }

    fn unshown(&mut self, _: Option<u64>) {}
}

/// A P010 picture's planes, as 10-bit codes.
fn planes(data: &[u8], [w, h]: [u32; 2]) -> Picture {
    let samples: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b) >> 6)
        .collect();
    let luma = (w * h) as usize;
    let [cw, ch] = [w, h].map(|s| s.div_ceil(2) as usize);
    let chroma = &samples[luma..luma + 2 * cw * ch];
    Picture {
        size: [w, h],
        planes: [
            samples[..luma].to_vec(),
            chroma.iter().step_by(2).copied().collect(),
            chroma.iter().skip(1).step_by(2).copied().collect(),
        ],
    }
}

/// Whether the decoder is given RPUs, and whether it processes pictures.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reshape {
    No,
    Processed,
    Unprocessed,
}

/// Pictures put out, each its P010 bytes and size.
type Pictures = Vec<(Vec<u8>, [u32; 2])>;

/// Each picture of `name` the H.265 decoder on device `index` puts out, with the pass and the
/// picture shader (keeping the size and depth) when `reshape`, and the tags asked for.
fn decode(
    gpu: &crate::Gpu,
    index: usize,
    reshape: Reshape,
) -> Result<(Pictures, Vec<Option<u64>>), DecodeError> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = std::fs::read(path.join("tests/files/hevc-main10-176x144.h265")).unwrap();
    let limits = Limits::default();
    let tags = Rc::new(RefCell::new(Vec::new()));
    let mut out = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        out.push((frame.data.to_vec(), frame.size));
        Ok(())
    };
    let mut decoder = gpu.hevc_decoder(Some(index), &limits);
    if reshape != Reshape::No {
        if reshape == Reshape::Processed {
            decoder.set_process(Some(Process::default()))?;
        }
        decoder.set_reshaping(Some(Box::new(Recorder(tags.clone()))));
    }
    let mut unit = 0u64;
    for nal in annex_b(&data) {
        let vcl = nal.first().is_some_and(|b| (b >> 1) & 0x3F < 32);
        if vcl && nal.get(2).is_some_and(|b| b & 0x80 != 0) {
            unit += 1;
            decoder.set_tag(Some(unit));
        }
        decoder.push(nal, &mut sink)?;
    }
    decoder.finish(&mut sink)?;
    drop(decoder);
    let tags = tags.borrow().clone();
    Ok((out, tags))
}

/// Run on a machine whose GPU decodes H.265 through Vulkan Video and runs compute shaders. On
/// every such device, each 10-bit picture through Dolby Vision profile 5's pass and the picture
/// shader (size and depth kept) must be what the CPU reference makes of the same picture decoded
/// without it, with the RPU of the access unit it came from, within one code value but for one
/// sample in 10,000 (and never more than 16), as `processes_pictures_on_their_way_out` allows.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265 and runs compute shaders"]
fn turns_profile_5_into_hdr10_as_the_cpu_reference_does() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let mut runs = 0;
        for index in 0..gpu.0.devices.len() {
            let Ok((base, _)) = decode(gpu, index, Reshape::No) else {
                continue;
            };
            let (got, tags) = match decode(gpu, index, Reshape::Processed) {
                Ok(got) => got,
                Err(DecodeError::Unsupported(_)) => continue,
                Err(e) => panic!("device {index}: {e}"),
            };
            runs += 1;
            assert_eq!(got.len(), base.len());
            assert_eq!(tags.len(), got.len());
            let mut distinct = tags.clone();
            distinct.sort_unstable();
            distinct.dedup();
            assert_eq!(
                distinct.len(),
                tags.len(),
                "each picture its own access unit"
            );
            let limits = Limits::default();
            let (mut samples, mut worst, mut off) = (0, [0u16; 3], 0);
            for (((picture, size), (decoded, _)), tag) in got.iter().zip(&base).zip(&tags) {
                let step = fixture(tag.unwrap_or(0), false);
                let ipt = compose(&step.composer, &planes(decoded, *size), &limits).unwrap();
                let want = to_hdr10(&step.conversion, &ipt, &limits).unwrap();
                let have = planes(picture, *size);
                let mut here = [(0u16, 0usize, 0usize); 3];
                for (((w, h), a), b) in worst
                    .iter_mut()
                    .zip(&mut here)
                    .zip(&want.planes)
                    .zip(&have.planes)
                {
                    for (i, (x, y)) in a.iter().zip(b).enumerate() {
                        let d = x.abs_diff(*y);
                        *w = (*w).max(d);
                        if d > h.0 {
                            h.0 = d;
                            h.2 = i;
                        }
                        h.1 += usize::from(d > 1);
                        samples += 1;
                    }
                }
                off += here.iter().map(|h| h.1).sum::<usize>();
                eprintln!("  tag {tag:?}: largest, count over 1 and where: {here:?}");
            }
            eprintln!(
                "device {index}: {} pictures, {samples} samples, largest differences {worst:?}",
                got.len()
            );
            eprintln!("device {index}: {off} of {samples} samples more than one off");
            assert!(worst.iter().all(|&d| d <= 16), "device {index}: {worst:?}");
            assert!(
                off * 10_000 <= samples,
                "device {index}: {off} of {samples}"
            );
        }
        assert!(runs > 0, "no device decodes H.265 and runs the shader");
    });
}

/// Run on a machine whose GPU decodes H.265 through Vulkan Video. RPUs given to a decoder that
/// doesn't process its pictures are refused, rather than the pictures put out as IPT.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265"]
fn refuses_rpus_without_processing() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let mut runs = 0;
        for index in 0..gpu.0.devices.len() {
            if decode(gpu, index, Reshape::No).is_err() {
                continue;
            }
            runs += 1;
            let refused = decode(gpu, index, Reshape::Unprocessed);
            assert!(
                matches!(refused, Err(DecodeError::Unsupported(_))),
                "device {index}"
            );
        }
        assert!(runs > 0, "no device decodes H.265");
    });
}

/// Run as [`turns_profile_5_into_hdr10_as_the_cpu_reference_does`]. On every such device, each
/// picture through Dolby Vision profile 5's pass and the picture shader while later pictures
/// decode must be the one made with everything one after another, byte for byte, in the same
/// order, from the RPUs of the same tags.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265 and runs compute shaders"]
fn reshapes_beside_decoding_as_one_after_another() {
    use super::super::overlap::hooks::hooked;
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let (mut runs, mut beside) = (0, 0);
        for index in 0..gpu.0.devices.len() {
            let (serial, counts) = hooked(true, false, || decode(gpu, index, Reshape::Processed));
            let (serial, serial_tags) = match serial {
                Ok(got) => got,
                Err(DecodeError::Unsupported(_)) => continue,
                Err(e) => panic!("device {index}: {e}"),
            };
            assert_eq!(counts.tails, 0, "device {index}");
            let (overlapped, counts) =
                hooked(false, false, || decode(gpu, index, Reshape::Processed));
            let (overlapped, tags) = overlapped.unwrap();
            runs += 1;
            assert_eq!(overlapped.len(), serial.len(), "device {index}");
            for (i, (a, b)) in serial.iter().zip(&overlapped).enumerate() {
                assert!(a == b, "device {index}: picture {i} differs");
            }
            assert_eq!(tags, serial_tags, "device {index}");
            let shown = serial.len() as u64;
            assert!(counts.tails == 0 || counts.tails == shown, "{counts:?}");
            beside += usize::from(counts.tails > 0);
            eprintln!(
                "device {index}: {shown} pictures the same, {} beside decoding",
                counts.tails
            );
        }
        assert!(runs > 0, "no device decodes H.265 and runs the shader");
        assert!(beside > 0, "no device processes on a queue of its own");
    });
}
