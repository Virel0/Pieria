use std::cell::RefCell;
use std::rc::Rc;

use pieria_gpu::picture::burn::{Bitmap, Coding};
use pieria_gpu::picture::{Colour, Matrix};

use pieria_deinterlace::First;

use super::*;

const AMD: u32 = 0x1002;

fn listed(devices: &[(&str, u32)]) -> Vec<(String, u32)> {
    devices.iter().map(|(n, v)| ((*n).to_owned(), *v)).collect()
}

#[test]
fn pictures_are_processed_on_the_decoding_gpus_vulkan_device() {
    // The processor's own GPU first, as a machine with both lists them: never that one.
    let both = listed(&[("Integrated", AMD), ("Card", NVIDIA)]);
    assert_eq!(vulkan_device("Card", &both), Some(1));
    // CUDA's name isn't Vulkan's: the one NVIDIA device there is.
    assert_eq!(vulkan_device("Card (CUDA's name)", &both), Some(1));
    // Two cards: the one of the decoder's name.
    let two = listed(&[("Card A", NVIDIA), ("Card B", NVIDIA)]);
    assert_eq!(vulkan_device("Card B", &two), Some(1));
}

#[test]
fn no_device_is_guessed() {
    // No NVIDIA device, even one of the same name.
    assert_eq!(vulkan_device("Card", &listed(&[("Card", AMD)])), None);
    assert_eq!(vulkan_device("Card", &[]), None);
    // Two NVIDIA devices and neither, or both, of the decoder's name.
    let two = listed(&[("Card A", NVIDIA), ("Card B", NVIDIA)]);
    assert_eq!(vulkan_device("Card", &two), None);
    let twins = listed(&[("Card", NVIDIA), ("Card", NVIDIA)]);
    assert_eq!(vulkan_device("Card", &twins), None);
}

fn host(vulkan: &OnceCell<Gpu>) -> Host<'_> {
    Host {
        vulkan,
        device: None,
        scaling: None,
        driver: None,
        limits: Limits::default(),
        whole: Vec::new(),
        buffers: None,
        processes: Processes::default(),
        overlays: None,
        shader: None,
        shown: 0,
    }
}

#[test]
fn a_pictures_depth_follows_its_bytes() {
    let frame = |data: &'static [u8]| Frame {
        size: [2, 2],
        data,
        order: 0,
        tag: None,
    };
    assert_eq!(depth_of(&frame(&[0; 6])), 8);
    assert_eq!(depth_of(&frame(&[0; 12])), 10);
}

#[test]
fn unprocessed_pictures_pass_as_decoded_with_their_tags() {
    let vulkan = OnceCell::new();
    let mut host = host(&vulkan);
    let data = [7_u8; 6];
    let frame = Frame {
        size: [2, 2],
        data: &data,
        order: 5,
        tag: Some(9),
    };
    let mut got = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        got.push((f.size, f.data.to_vec(), f.order, f.tag));
        Ok(())
    };
    host.picture((&frame, None), ("Card", Some(8)), &mut sink)
        .map_err(|s| s.failure.message)
        .unwrap();
    assert_eq!(got, [([2, 2], data.to_vec(), 5, Some(9))]);
    // Vulkan was never opened for it.
    assert!(vulkan.get().is_none());
}

/// A picture's index, tag and size, as bitmaps for it were asked for.
type Request = (u64, Option<u64>, [u32; 2]);

/// Overlays that note what they're asked for and burn nothing in.
struct Asked(Rc<RefCell<Vec<Request>>>);

impl Overlays for Asked {
    fn bitmaps(&mut self, _: u64, _: [u32; 2]) -> Result<Vec<Bitmap>, DecodeError> {
        panic!("asked without the picture's tag");
    }
    fn tagged_bitmaps(
        &mut self,
        index: u64,
        tag: Option<u64>,
        size: [u32; 2],
    ) -> Result<Vec<Bitmap>, DecodeError> {
        self.0.borrow_mut().push((index, tag, size));
        Ok(Vec::new())
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU whose Vulkan driver runs compute shaders"]
fn processed_pictures_keep_their_tags_and_ask_for_bitmaps_by_them() {
    let limits = Limits::default();
    let name = pieria_gpu::capabilities(&limits)
        .devices
        .into_iter()
        .find(|d| d.vendor_id == NVIDIA)
        .map(|d| d.name)
        .expect("an NVIDIA device");
    let vulkan = OnceCell::new();
    let mut host = host(&vulkan);
    let half = Process {
        size: Some([32, 16]),
        ..Process::default()
    };
    host.processes.set(None, half);
    let asked = Rc::new(RefCell::new(Vec::new()));
    host.overlays = Some(Box::new(Asked(asked.clone())));
    // A grey 64x32 NV12 picture, twice, out of order by tag as B pictures come.
    let data = vec![128_u8; 64 * 32 * 3 / 2];
    let mut got = Vec::new();
    for (order, tag) in [(0, 4_u64), (1, 2)] {
        let frame = Frame {
            size: [64, 32],
            data: &data,
            order,
            tag: Some(tag),
        };
        let mut sink = |f: &Frame<'_>| {
            got.push((f.size, f.data.len(), f.order, f.tag));
            assert!(f.data.iter().all(|&v| v == 128), "grey stays grey");
            Ok(())
        };
        host.picture((&frame, None), (&name, None), &mut sink)
            .map_err(|s| s.failure.message)
            .unwrap();
    }
    let bytes = 32 * 16 * 3 / 2;
    assert_eq!(
        got,
        [([32, 16], bytes, 0, Some(4)), ([32, 16], bytes, 1, Some(2))]
    );
    assert_eq!(
        *asked.borrow(),
        [(0, Some(4), [32, 16]), (1, Some(2), [32, 16])]
    );
}

/// Decodes a 10-bit test stream on the processor, its pictures processed as `process` says on the
/// first Vulkan device that's a GPU if there's a `process`: each picture's bytes.
fn ten_bits_on_the_processor(process: Option<Process>) -> Vec<Vec<u8>> {
    use crate::gpu_decode::cpu;
    let limits = Limits::default();
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/hevc-main10-176x144.h265");
    let data = std::fs::read(path).unwrap();
    let vulkan = OnceCell::new();
    let host = process.map(|_| {
        let devices = pieria_gpu::capabilities(&limits).devices;
        let device = devices.iter().position(|d| d.kind != "cpu");
        (&vulkan, device.expect("a GPU"))
    });
    let mut got = Vec::new();
    let codec = pieria_gpu::decode::Codec::H265;
    cpu::with_decoder(codec, (None, &limits), host, |d| {
        if let (Decoder::Hosted(d), Some(process)) = (&mut *d, process) {
            d.set_process(process);
        }
        let mut sink = |f: &Frame<'_>| {
            got.push(f.data.to_vec());
            Ok(())
        };
        for unit in pieria_headers::nal::annex_b(&data) {
            d.push(unit, &mut sink)?;
        }
        d.finish(&mut sink)
    })
    .map_err(|s| s.failure.message)
    .unwrap();
    got
}

#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn ten_bit_pictures_of_the_processor_come_out_at_eight_bits() {
    let deep = ten_bits_on_the_processor(None);
    let shallow = ten_bits_on_the_processor(Some(Process {
        bit_depth: Some(8),
        ..Process::default()
    }));
    assert_eq!((deep.len(), shallow.len()), (12, 12));
    for (p010, nv12) in deep.iter().zip(&shallow) {
        assert_eq!(p010.len(), 2 * nv12.len());
        for (ten, &eight) in p010.as_chunks::<2>().0.iter().zip(nv12) {
            let ten = i32::from(u16::from_le_bytes(*ten) >> 6);
            assert!((ten - 4 * i32::from(eight)).abs() <= 4, "{ten} as {eight}");
        }
    }
}

/// Overlays that cover each picture's top left corner in red.
struct Red;

impl Overlays for Red {
    fn bitmaps(&mut self, _: u64, _: [u32; 2]) -> Result<Vec<Bitmap>, DecodeError> {
        Ok(vec![Bitmap {
            x: 0,
            y: 0,
            width: 16,
            height: 16,
            pixels: [255, 0, 0, 255].repeat(16 * 16).into(),
            alpha: 255,
        }])
    }
}

/// Pictures whose sequences differ in the matrix alone, which only what's burned in takes: each
/// comes out as where every picture is of its sequence.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn bitmaps_are_burned_in_with_the_pictures_own_matrix() {
    let limits = Limits::default();
    let devices = pieria_gpu::capabilities(&limits).devices;
    let device = devices.iter().position(|d| d.kind != "cpu").expect("a GPU");
    let burned = |matrices: [Matrix; 2]| {
        let vulkan = OnceCell::new();
        let mut host = host(&vulkan);
        host.device = Some(device);
        host.overlays = Some(Box::new(Red));
        for (tag, matrix) in (0..).zip(matrices) {
            let process = Process {
                burn_in: Some(Coding {
                    matrix,
                    full_range: false,
                }),
                ..Process::default()
            };
            host.processes.set(Some(tag), process);
        }
        let data = vec![128_u8; 64 * 32 * 3 / 2];
        let mut got = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            got.push(f.data.to_vec());
            Ok(())
        };
        for tag in 0..2 {
            let frame = Frame {
                size: [64, 32],
                data: &data,
                order: 0,
                tag: Some(tag),
            };
            host.picture((&frame, None), ("", Some(8)), &mut sink)
                .map_err(|s| s.failure.message)
                .unwrap();
        }
        host.drain(&mut sink)
            .map_err(|s| s.failure.message)
            .unwrap();
        got
    };
    let [sd, hd] = [Matrix::Bt601, Matrix::Bt709].map(|m| burned([m; 2]).remove(0));
    assert_ne!(sd, hd);
    assert_eq!(burned([Matrix::Bt601, Matrix::Bt709]), [sd, hd]);
}

/// A picture made on the processor goes on in the buffer it was made in, and the buffer given back
/// is the next one's; a picture handed on otherwise is copied into that.
#[test]
fn pictures_made_here_are_handed_over_and_not_copied() {
    let vulkan = OnceCell::new();
    let buffers = Rc::new(Buffers::default());
    let mut host = host(&vulkan);
    host.scaling = Some(Scaling::new(&Limits::default()));
    host.buffers = Some(Rc::clone(&buffers));
    host.processes.set(
        None,
        Process {
            size: Some([2, 2]),
            ..Process::default()
        },
    );
    let frame = Frame {
        size: [4, 4],
        data: &[90; 24],
        order: 0,
        tag: None,
    };
    let mut room = Vec::with_capacity(64);
    let given = room.as_ptr();
    let mut made = Vec::new();
    for _ in 0..2 {
        let mut sink = |f: &Frame<'_>| {
            assert_eq!((f.size, f.data), ([2, 2], &[][..]));
            made = buffers.take(f, std::mem::take(&mut room));
            Ok(())
        };
        assert!(host.picture((&frame, None), ("", None), &mut sink).is_ok());
        assert_eq!(made, [90; 6]);
    }
    assert_eq!(made.as_ptr(), given);
    let copied = buffers.take(&frame, vec![1; 3]);
    assert_eq!(copied, [90; 24]);
}

/// A GPU's encoder reads pictures whole, with Cb and Cr in turns; the processor's takes them apart.
#[test]
fn pictures_made_here_for_a_gpus_encoder_have_chroma_in_pairs() {
    let vulkan = OnceCell::new();
    // Cb is 60 and Cr 200.
    let mut data = vec![90; 16];
    data.extend([60, 200].repeat(4));
    let frame = Frame {
        size: [4, 4],
        data: &data,
        order: 0,
        tag: None,
    };
    let made = |whole| {
        let buffers = Rc::new(Buffers::new(whole));
        let mut host = host(&vulkan);
        host.scaling = Some(Scaling::new(&Limits::default()));
        host.buffers = Some(Rc::clone(&buffers));
        let process = Process {
            size: Some([4, 2]),
            ..Process::default()
        };
        host.processes.set(None, process);
        let mut made = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            made = buffers.take(f, Vec::new());
            Ok(())
        };
        assert!(host.picture((&frame, None), ("", None), &mut sink).is_ok());
        (buffers.chroma(), made.split_off(8))
    };
    assert_eq!(made(true), (Chroma::Pairs, vec![60, 200, 60, 200]));
    assert_eq!(made(false), (Chroma::Planes, vec![60, 60, 200, 200]));
}

/// Without a driver that takes them, pictures for one are refused rather than passed on as they are.
#[test]
fn pictures_no_driver_processes_are_refused() {
    if !pieria_vaapi::render_nodes().is_empty() {
        return;
    }
    let vulkan = OnceCell::new();
    let mut host = host(&vulkan);
    host.driver = Some(Driver::new(None, &Limits::default()));
    let other = Colour::Matrix {
        from: Matrix::Bt601,
        to: Matrix::Bt709,
    };
    for colour in [Colour::Keep, other] {
        let process = Process {
            size: Some([2, 2]),
            colour,
            ..Process::default()
        };
        host.processes.set(None, process);
        let frame = Frame {
            size: [4, 4],
            data: &[90; 24],
            order: 0,
            tag: None,
        };
        let mut sink = |_: &Frame<'_>| panic!("a picture handed on");
        let refused = host.picture((&frame, None), ("", None), &mut sink);
        assert_eq!(refused.unwrap_err().failure.code, 4);
    }
}

/// The frames of an H.264 stream made whole and processed as `process` says for an encoder that takes
/// them `whole` or not, or none: read where the decoder has them if `in_place`, or out of copies. Each as
/// NV12, Cb and Cr put back in turns.
fn interlaced(
    stream: &[u8],
    in_place: bool,
    process: &Process,
    whole: Option<bool>,
) -> Vec<Vec<u8>> {
    let vulkan = OnceCell::new();
    let buffers = whole.map(|whole| Rc::new(Buffers::new(whole)));
    let mut host = host(&vulkan);
    host.scaling = Some(Scaling::new(&host.limits));
    host.buffers = buffers.clone();
    host.processes.set(None, *process);
    if process.burn_in.is_some() {
        host.overlays = Some(Box::new(Red));
    }
    let mut got = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        let [w, h] = f.size.map(|side| side as usize);
        let Some(buffers) = &buffers else {
            got.push(f.data.to_vec());
            return Ok(());
        };
        if let Some(shared) = buffers.take_shared() {
            let mut copy = Vec::new();
            for (plane, [wide, high]) in [[w, h], [w / 2, h / 2], [w / 2, h / 2]].iter().enumerate()
            {
                let (samples, stride) = shared.plane(plane);
                let lines = samples.chunks(stride).take(*high);
                copy.extend(lines.flat_map(|line| line[..*wide].to_vec()));
            }
            got.push(pairs([w, h], &copy));
            return Ok(());
        }
        let made = buffers.take(f, vec![3; 7]);
        got.push(match buffers.chroma() {
            Chroma::Planes => pairs([w, h], &made),
            Chroma::Pairs => made,
        });
        Ok(())
    };
    let fields = super::super::cpu::fields::Fields::default();
    let mut stage = Deinterlacing::new(Rc::clone(&fields), vec![0], &Limits::default());
    let mut count = 0;
    let mut each = |f: &pieria_h264::Frame<'_>| {
        // Now and then a frame that is whole, either field first.
        fields.set(match count % 9 {
            4 => None,
            5..9 => Some(First::Bottom),
            _ => Some(First::Top),
        });
        count += 1;
        let held = Held::H264(f);
        let mut data = Vec::new();
        held.pack(&mut data);
        let (data, held) = match in_place {
            true => (&[][..], Some(&held)),
            false => (data.as_slice(), None),
        };
        let frame = Frame {
            size: f.size,
            data,
            order: f.order,
            tag: None,
        };
        let mut to = |frame: &Frame<'_>, samples: Samples<'_>| {
            host.given((frame, samples), ("", None), &mut sink)
        };
        assert!(stage.picture((&frame, held), &mut to).is_ok());
        Ok(())
    };
    let mut decoder = pieria_h264::Decoder::new(&Limits::default());
    decoder.set_in_place(true);
    for nal in pieria_headers::nal::annex_b(stream) {
        decoder.push(nal, &mut each).unwrap();
    }
    decoder.finish(&mut each).unwrap();
    let mut to = |frame: &Frame<'_>, samples: Samples<'_>| {
        host.given((frame, samples), ("", None), &mut sink)
    };
    assert!(stage.finish(&mut to).is_ok());
    assert_eq!(got.len(), count);
    got
}

/// I420's `picture` as NV12.
fn pairs([w, h]: [usize; 2], picture: &[u8]) -> Vec<u8> {
    let (luma, chroma) = picture.split_at(w * h);
    let (cb, cr) = chroma.split_at(chroma.len() / 2);
    let chroma = cb.iter().zip(cr).flat_map(|(&cb, &cr)| [cb, cr]);
    luma.iter().copied().chain(chroma).collect()
}

/// Interlaced frames read where the decoder has them, and made whole a line at a time as they are scaled,
/// come out as those made of copies do: of frames and of fields decoded apart, mixed or unpaired.
#[test]
fn interlaced_frames_come_out_the_same_where_they_are_as_copied() {
    let streams: [&[u8]; 5] = [
        include_bytes!("../../../../pieria-h264/tests/files/mbaff-paff.h264"),
        include_bytes!("../../../../pieria-h264/tests/files/paff-mixed.h264"),
        include_bytes!("../../../../pieria-h264/tests/files/paff-fields.h264"),
        include_bytes!("../../../../pieria-h264/tests/files/paff-unpaired.h264"),
        include_bytes!("../../../../pieria-h264/tests/files/crop-122x92.h264"),
    ];
    let burn_in = Some(Coding {
        matrix: Matrix::Bt709,
        full_range: false,
    });
    let change = Colour::Matrix {
        from: Matrix::Bt601,
        to: Matrix::Bt709,
    };
    for (size, burn_in, colour) in [
        (None, None, Colour::Keep),
        (Some([48, 40]), None, Colour::Keep),
        (Some([48, 40]), burn_in, Colour::Keep),
        (None, burn_in, Colour::Keep),
        (Some([48, 40]), None, change),
    ] {
        let process = Process {
            size,
            burn_in,
            colour,
            ..Process::default()
        };
        for stream in streams {
            for whole in [None, Some(false), Some(true)] {
                let [there, copied] =
                    [true, false].map(|in_place| interlaced(stream, in_place, &process, whole));
                assert!(there == copied, "{size:?} {whole:?}");
            }
        }
    }
}
