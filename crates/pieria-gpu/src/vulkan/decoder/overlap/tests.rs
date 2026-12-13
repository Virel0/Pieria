use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use pieria_core::Limits;
use pieria_headers::nal::annex_b;

use super::hooks::{Counts, hooked};
use crate::Gpu;
use crate::decode::{DecodeError, Frame};
use crate::picture::burn::{Bitmap, Coding, Overlays};
use crate::picture::{Colour, Filter, Light, Matrix, Process, SDR_WHITE, Transfer};
use crate::vulkan::decoder::{Decoder, FrontEnd, READBACKS};

/// Bitmaps asked for, by the index of the picture put out and its tag.
type Asked = Rc<RefCell<Vec<(u64, Option<u64>)>>>;

/// Gives each picture put out a bitmap whose place, size and colour follow its tag, so a
/// picture given another's tag or bitmap comes out otherwise, noting what it was asked for.
struct Marks(Asked);

impl Overlays for Marks {
    fn bitmaps(&mut self, index: u64, size: [u32; 2]) -> Result<Vec<Bitmap>, DecodeError> {
        self.tagged_bitmaps(index, None, size)
    }

    fn tagged_bitmaps(
        &mut self,
        index: u64,
        tag: Option<u64>,
        [width, height]: [u32; 2],
    ) -> Result<Vec<Bitmap>, DecodeError> {
        self.0.borrow_mut().push((index, tag));
        let t = tag.unwrap_or(99) as u32;
        let (w, h) = (9 + t % 13, 5 + t % 7);
        let pixels: Vec<u8> = (0..w * h)
            .flat_map(|i| [(i * 7 + t * 31) as u8, (t * 53) as u8, (i * 3) as u8, 255])
            .collect();
        Ok(vec![Bitmap {
            x: (t * 11 % width) as i32 - 3,
            y: (t * 5 % height) as i32 - 2,
            width: w,
            height: h,
            pixels: Arc::from(pixels),
            alpha: 128 + (t % 128) as u8,
        }])
    }
}

/// What a decoder put out: each picture's bytes and size, in order, and the bitmaps asked for.
#[derive(PartialEq, Eq)]
struct Out {
    pictures: Vec<(Vec<u8>, [u32; 2])>,
    asked: Vec<(u64, Option<u64>)>,
}

fn test_file(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// The units of the stream `name`: NAL units, or AV1's temporal units.
fn units(name: &str) -> Vec<Vec<u8>> {
    let data = std::fs::read(test_file(name)).unwrap();
    if name.ends_with(".obu") {
        let limits = Limits::default();
        let units = pieria_headers::av1::temporal_units(&data, &limits).unwrap();
        units.into_iter().map(<[u8]>::to_vec).collect()
    } else {
        annex_b(&data).into_iter().map(<[u8]>::to_vec).collect()
    }
}

/// Every picture a decoder with front end `F` on device `index` puts out of `units` through
/// `process`, each unit tagged with its place, with `Marks`' bitmaps burned in if `burn`.
fn decode<F: FrontEnd>(
    gpu: &Gpu,
    index: usize,
    units: &[Vec<u8>],
    process: Process,
    burn: bool,
) -> Result<Out, DecodeError> {
    let limits = Limits::default();
    let mut decoder = Decoder::<F>::new(&gpu.0, Some(index), &limits);
    let process = Process {
        burn_in: burn.then_some(Coding {
            matrix: Matrix::Bt709,
            full_range: false,
        }),
        ..process
    };
    decoder.set_process(Some(process))?;
    let asked = Asked::default();
    decoder.set_overlays(Some(Box::new(Marks(asked.clone()))));
    let mut pictures = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        pictures.push((frame.data.to_vec(), frame.size));
        Ok(())
    };
    for (place, unit) in (0u64..).zip(units) {
        decoder.set_tag(Some(place));
        decoder.push(unit, &mut sink)?;
    }
    decoder.finish(&mut sink)?;
    drop(decoder);
    let asked = asked.borrow().clone();
    Ok(Out { pictures, asked })
}

/// [`decode`] with the front end `name`'s extension calls for, under the hooks.
fn run(
    gpu: &Gpu,
    index: usize,
    name: &str,
    (process, burn): (Process, bool),
    (serial, hold): (bool, bool),
) -> (Result<Out, DecodeError>, Counts) {
    let units = units(name);
    hooked(serial, hold, || {
        if name.ends_with(".h264") {
            decode::<crate::decode::Stream>(gpu, index, &units, process, burn)
        } else if name.ends_with(".h265") {
            decode::<crate::decode::hevc::Stream>(gpu, index, &units, process, burn)
        } else {
            decode::<crate::decode::av1::Stream>(gpu, index, &units, process, burn)
        }
    })
}

/// The pictures ffmpeg's decoder puts out of `name`, as its CRC file lists them.
fn expected_pictures(name: &str) -> usize {
    let (stem, _) = name.rsplit_once('.').unwrap();
    let crcs = std::fs::read_to_string(test_file(&format!("{stem}.crc"))).unwrap();
    crcs.lines().count()
}

fn tone_map() -> Process {
    Process {
        size: Some([97, 55]),
        bit_depth: Some(8),
        filter: Filter::Bicubic,
        colour: Colour::ToneMap {
            transfer: Transfer::Pq,
            light: Light::default(),
            target: SDR_WHITE,
        },
        ..Process::default()
    }
}

fn matrix(size: Option<[u32; 2]>) -> Process {
    Process {
        size,
        colour: Colour::Matrix {
            from: Matrix::Bt601,
            to: Matrix::Bt709,
        },
        ..Process::default()
    }
}

/// Run on a machine whose GPU decodes H.264, H.265 or AV1 through Vulkan Video and runs compute
/// shaders, as `vulkan::decoder`'s tests say. On every such device, every picture processed
/// while later pictures decode must be the one processed with everything one after another,
/// byte for byte, in the same order, with the same bitmaps asked for by the same tags: through
/// B-pyramids, open GOPs whose CRA pictures' leading pictures come out first, tone mapping,
/// changes of matrix and size, and bitmaps burned in. Where the device processes on a queue of
/// its own, every picture must have gone on the second timeline.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes video and runs compute shaders"]
fn processes_beside_decoding_as_one_after_another() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let cases = [
            ("pyramid-176x144.h264", matrix(Some([97, 55])), true),
            ("high-176x144.h264", matrix(None), false),
            ("hevc-pyramid-176x144.h265", matrix(Some([176, 144])), true),
            ("hevc-open-gop-176x144.h265", matrix(Some([120, 90])), false),
            ("hevc-main10-176x144.h265", tone_map(), true),
            ("av1-access-256x144.obu", matrix(Some([131, 77])), true),
            ("av1-grain10-256x144.obu", tone_map(), false),
        ];
        let (mut runs, mut beside) = (0, 0);
        for (name, process, burn) in cases {
            for index in 0..gpu.0.devices.len() {
                let (serial, counts) = run(gpu, index, name, (process, burn), (true, false));
                let serial = match serial {
                    Ok(out) => out,
                    Err(DecodeError::Unsupported(_)) => continue,
                    Err(e) => panic!("{name} on device {index}: {e}"),
                };
                assert_eq!(counts.tails, 0, "{name} on device {index}");
                let (overlapped, counts) = run(gpu, index, name, (process, burn), (false, false));
                let overlapped = overlapped.unwrap();
                runs += 1;
                let shown = serial.pictures.len();
                assert_eq!(shown, expected_pictures(name), "{name} on device {index}");
                assert_eq!(overlapped.pictures.len(), shown, "{name} on device {index}");
                for (i, (a, b)) in serial.pictures.iter().zip(&overlapped.pictures).enumerate() {
                    assert!(a == b, "{name} on device {index}: picture {i} differs");
                }
                assert_eq!(serial.asked, overlapped.asked, "{name} on device {index}");
                assert_eq!(serial.asked.len(), if burn { shown } else { 0 });
                assert!(
                    counts.tails == 0 || counts.tails == shown as u64,
                    "{name} on device {index}: {counts:?}"
                );
                beside += usize::from(counts.tails > 0);
                eprintln!(
                    "{name} on device {index}: {shown} pictures the same, {} beside decoding",
                    counts.tails
                );
            }
        }
        assert!(runs > 0, "no device decodes and runs the shader");
        assert!(beside > 0, "no device processes on a queue of its own");
    });
}

/// Run as above. With pictures held back until their readback buffer is wanted again, every
/// picture past the ring's first must find the ring full and wait for the oldest, whose
/// processing on the second timeline was submitted before: the decoder must neither stop for
/// good nor put out other pictures than with nothing held. Counted, not timed.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265 and runs compute shaders"]
fn waits_for_a_full_ring_without_deadlock() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let name = "hevc-pyramid-176x144.h265";
        let shown = expected_pictures(name) as u64;
        assert!(shown > READBACKS as u64);
        let case = (matrix(Some([97, 55])), true);
        let (mut runs, mut beside) = (0, 0);
        for index in 0..gpu.0.devices.len() {
            let (free, counts) = run(gpu, index, name, case, (false, false));
            let free = match free {
                Ok(out) => out,
                Err(DecodeError::Unsupported(_)) => continue,
                Err(e) => panic!("device {index}: {e}"),
            };
            let tails = counts.tails;
            beside += usize::from(tails > 0);
            for serial in [false, true] {
                let (held, counts) = run(gpu, index, name, case, (serial, true));
                let held = held.unwrap();
                runs += 1;
                assert!(
                    held == free,
                    "device {index}, serial {serial}: other pictures"
                );
                let want = Counts {
                    tails: if serial { 0 } else { tails },
                    ring_full: shown - READBACKS as u64,
                    tail_waits: if serial { 0 } else { tails },
                    fills: 0,
                };
                assert_eq!(counts, want, "device {index}, serial {serial}");
                eprintln!("device {index}, serial {serial}: {counts:?}");
            }
        }
        assert!(runs > 0, "no device decodes H.265 and runs the shader");
        assert!(beside > 0, "no device processes on a queue of its own");
    });
}

/// Run on a machine whose GPU decodes H.264 through Vulkan Video and runs compute shaders. A
/// stream with three pictures dropped, whose frames inferred for the gap are filled from another
/// picture where the driver lets decoded pictures be copied: processed while later pictures
/// decode, its pictures must be those processed one after another, byte for byte, and only the
/// copies into the shader's input planes, one a picture, may wait for the shader, not the
/// fills. Somewhere the fills must have run beside the second timeline.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.264 and runs compute shaders"]
fn fills_gaps_without_waiting_for_the_shader() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../pieria-headers/tests/files/h264/gaps.h264");
        let units: Vec<Vec<u8>> = annex_b(&std::fs::read(path).unwrap())
            .into_iter()
            .map(<[u8]>::to_vec)
            .collect();
        let process = matrix(Some([33, 21]));
        let decode = |index, serial| {
            hooked(serial, false, || {
                decode::<crate::decode::Stream>(gpu, index, &units, process, true)
            })
        };
        let (mut runs, mut filled) = (0, 0);
        for index in 0..gpu.0.devices.len() {
            let (serial, counts) = decode(index, true);
            let serial = match serial {
                Ok(out) => out,
                Err(DecodeError::Unsupported(_)) => continue,
                Err(e) => panic!("device {index}: {e}"),
            };
            assert_eq!((counts.tails, counts.tail_waits), (0, 0), "device {index}");
            let (overlapped, counts) = decode(index, false);
            let overlapped = overlapped.unwrap();
            runs += 1;
            assert_eq!(serial.pictures.len(), 9, "device {index}");
            assert!(serial == overlapped, "device {index}: other pictures");
            assert_eq!(
                counts.tail_waits, counts.tails,
                "device {index}: {counts:?}"
            );
            filled += usize::from(counts.tails > 0 && counts.fills > 0);
            eprintln!("device {index}: 9 pictures the same, {counts:?}");
        }
        assert!(runs > 0, "no device decodes H.264 and runs the shader");
        assert!(
            filled > 0,
            "no device filled a gap beside the second timeline"
        );
    });
}
