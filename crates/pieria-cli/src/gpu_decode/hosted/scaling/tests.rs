use pieria_gpu::picture::burn::Coding;
use pieria_gpu::picture::{Light, Matrix, Process, SDR_WHITE, Transfer};

use super::*;

/// What `process` makes of a grey 10-bit picture of 16 by 16: its size and bytes, or the status.
fn made(scaling: &mut Scaling, process: &Process) -> Result<([u32; 2], Vec<u8>), u8> {
    burned(scaling, process, Vec::new())
}

/// As [`made`], with `bitmaps` laid over it.
fn burned(
    scaling: &mut Scaling,
    process: &Process,
    bitmaps: Vec<Bitmap>,
) -> Result<([u32; 2], Vec<u8>), u8> {
    let data: Vec<u8> = [0x00, 0x80].repeat(16 * 16 * 3 / 2);
    let frame = Frame {
        size: [16, 16],
        data: &data,
        order: 3,
        tag: Some(7),
    };
    let mut got = Err(0);
    let mut sink = |f: &Frame<'_>| {
        assert_eq!((f.order, f.tag), (3, Some(7)));
        got = Ok((f.size, f.data.to_vec()));
        Ok(())
    };
    let settings = process.settings(frame.size, 10);
    scaling
        .picture(
            (&frame, None),
            (&settings, process),
            bitmaps,
            (None, &mut sink),
        )
        .map_err(|s| s.failure.code)?;
    got
}

#[test]
fn each_picture_is_scaled_as_its_own_settings_say() {
    let mut scaling = Scaling::new(&Limits::default());
    let to = |size, bit_depth| Process {
        size,
        bit_depth,
        ..Process::default()
    };
    // As it is, then smaller, then of its size but for its depth.
    let (size, bytes) = made(&mut scaling, &to(None, None)).unwrap();
    assert_eq!((size, bytes.len()), ([16, 16], 16 * 16 * 3));
    let half = made(&mut scaling, &to(Some([8, 8]), Some(8)));
    assert_eq!(half, Ok(([8, 8], vec![128; 96])));
    let whole = made(&mut scaling, &to(None, Some(8)));
    assert_eq!(whole, Ok(([16, 16], vec![128; 384])));
}

/// Tone mapping of `transfer` as `--tonemap sdr` asks for it.
fn tone_mapped(transfer: Transfer) -> Process {
    Process {
        bit_depth: Some(8),
        colour: Colour::ToneMap {
            transfer,
            light: Light::default(),
            target: SDR_WHITE,
        },
        ..Process::default()
    }
}

#[test]
fn hdr_becomes_narrow_sdr_from_either_range() {
    let mut scaling = Scaling::new(&Limits::default());
    // What code 512 shows in cd/m2 in the narrow range and the full one, in HLG after its system
    // gamma. None reaches the knee, so the signals are those lights' over 203, to the power of
    // 1/2.4.
    for (transfer, shown) in [(Transfer::Pq, [103.4, 92.7]), (Transfer::Hlg, [53.6, 50.8])] {
        for (input_full_range, light) in [false, true].into_iter().zip(shown) {
            let process = Process {
                input_full_range,
                ..tone_mapped(transfer)
            };
            let (_, bytes) = made(&mut scaling, &process).unwrap();
            let luma = 16.0 + 219.0 * (light / SDR_WHITE).powf(1.0 / 2.4);
            assert!(
                (f64::from(bytes[0]) - luma).abs() < 2.0,
                "{} for {luma}",
                bytes[0]
            );
            assert_eq!(bytes[256..], [128; 128]);
        }
    }
}

#[test]
fn what_takes_a_gpu_is_refused() {
    let mut scaling = Scaling::new(&Limits::default());
    let eight = Process {
        bit_depth: Some(8),
        ..Process::default()
    };
    for process in [
        Process {
            size: Some([8, 8]),
            ..Process::default()
        },
        Process {
            output_full_range: true,
            ..eight
        },
        Process {
            output_full_range: true,
            ..tone_mapped(Transfer::Pq)
        },
        Process {
            size: Some([1, 1]),
            ..eight
        },
    ] {
        assert_eq!(made(&mut scaling, &process), Err(4), "{process:?}");
    }
}

#[test]
fn bitmaps_are_laid_over_what_was_scaled_with_the_pictures_own_coding() {
    let mut scaling = Scaling::new(&Limits::default());
    let red = || {
        vec![Bitmap {
            x: 0,
            y: 0,
            width: 4,
            height: 2,
            pixels: [255, 0, 0, 255].repeat(8).into(),
            alpha: 255,
        }]
    };
    let to = |matrix| Process {
        size: Some([8, 8]),
        bit_depth: Some(8),
        burn_in: Some(Coding {
            matrix,
            full_range: false,
        }),
        ..Process::default()
    };
    // Red's code values: BT.601's, then BT.709's, though the bitmaps are the same.
    for (matrix, [y, cb, cr]) in [
        (Matrix::Bt601, [81, 90, 240]),
        (Matrix::Bt709, [63, 102, 240]),
    ] {
        let (size, bytes) = burned(&mut scaling, &to(matrix), red()).unwrap();
        assert_eq!((size, bytes.len()), ([8, 8], 96));
        assert_eq!(bytes[..5], [y, y, y, y, 128]);
        assert_eq!(bytes[8..13], [y, y, y, y, 128]);
        assert_eq!(bytes[16], 128);
        assert_eq!(bytes[64..69], [cb, cr, cb, cr, 128]);
        // Without them the next picture is as it was.
        let (_, clear) = made(&mut scaling, &to(matrix)).unwrap();
        assert_eq!(clear, [128; 96]);
    }
}

/// The decoder holds its picture under limits of its own; a scaler told to hold no more than one
/// allocation of the job's refused 10-bit pictures past 22 megapixels.
#[test]
fn a_picture_the_decoder_was_allowed_is_scaled() {
    let mut scaling = Scaling::new(&Limits {
        max_allocation: 100,
        ..Limits::default()
    });
    let half = Process {
        size: Some([8, 8]),
        bit_depth: Some(8),
        ..Process::default()
    };
    assert_eq!(made(&mut scaling, &half), Ok(([8, 8], vec![128; 96])));
}

#[test]
fn subtitles_lie_at_reference_white_in_hdr_pictures() {
    let mut scaling = Scaling::new(&Limits::default());
    let white = || {
        vec![Bitmap {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
            pixels: [255; 16].into(),
            alpha: 255,
        }]
    };
    // 203 cd/m2 is 58 % of PQ's signal and 75 % of HLG's; SDR's white is code 235.
    for (hdr, code) in [
        (Some(Transfer::Pq), 143),
        (Some(Transfer::Hlg), 180),
        (None, 235),
    ] {
        let process = Process {
            bit_depth: Some(8),
            burn_in: Some(Coding {
                matrix: Matrix::Bt709,
                full_range: false,
            }),
            burn_in_hdr: hdr,
            ..Process::default()
        };
        let (_, bytes) = burned(&mut scaling, &process, white()).unwrap();
        assert_eq!(bytes[..3], [code, code, 128], "{hdr:?}");
    }
}

/// The picture `shared`, of `size`, as I420.
fn copied(shared: &dyn pieria_h264enc::Shared, size: [u32; 2]) -> Vec<u8> {
    let [w, h] = size.map(|side| side as usize);
    let mut out = Vec::new();
    for (plane, w, h) in [(0, w, h), (1, w / 2, h / 2), (2, w / 2, h / 2)] {
        let (samples, stride) = shared.plane(plane);
        let lines = samples.chunks(stride).take(h);
        lines.for_each(|line| out.extend(&line[..w]));
    }
    out
}

/// Pictures the decoder holds go to the encoder as they lie there, or scaled with Cb and Cr apart,
/// and say so: they are what is handed on in turns otherwise. With subtitles over them they stay in
/// turns.
#[test]
fn pictures_handed_over_say_how_their_chroma_lies() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../pieria-h264/tests/files/crop-122x92.h264"
    );
    let stream = std::fs::read(path).unwrap();
    let process = |size| Process {
        size,
        burn_in: Some(Coding {
            matrix: Matrix::Bt601,
            full_range: false,
        }),
        ..Process::default()
    };
    let red = Bitmap {
        x: 8,
        y: 8,
        width: 4,
        height: 2,
        pixels: [255, 0, 0, 255].repeat(8).into(),
        alpha: 255,
    };
    for (size, bitmaps) in [
        (None, vec![]),
        (Some([62, 46]), vec![]),
        (None, vec![red.clone()]),
        (Some([62, 46]), vec![red]),
    ] {
        let process = process(size);
        let mut scaling = Scaling::new(&Limits::default());
        let buffers = Buffers::default();
        let mut pictures = 0;
        let mut each = |f: &pieria_h264::Frame<'_>| {
            let frame = Frame {
                size: f.size,
                data: f.data,
                order: f.order,
                tag: f.tag,
            };
            let settings = process.settings(frame.size, 8);
            let held = Held::H264(f);
            if !bitmaps.is_empty() {
                // One without, which nobody takes.
                let mut over = |_: &Frame<'_>| Ok(());
                let to = (Some(&buffers), &mut over as &mut Sink<'_>);
                let settings = (&settings, &process);
                let done = scaling.picture((&frame, Some(&held)), settings, vec![], to);
                assert!(done.is_ok());
            }
            let mut got = [Vec::new(), Vec::new()];
            for (over, got) in [None, Some(&buffers)].into_iter().zip(&mut got) {
                let mut sink = |f: &Frame<'_>| {
                    let shared = over.and_then(Buffers::take_shared);
                    let as_it_lies = over.is_some() && bitmaps.is_empty() && size.is_none();
                    assert_eq!(shared.is_some(), as_it_lies);
                    *got = match (shared, over) {
                        (Some(shared), _) => copied(&*shared, f.size),
                        (None, Some(over)) => over.take(f, Vec::new()),
                        (None, None) => f.data.to_vec(),
                    };
                    Ok(())
                };
                let to = (over, &mut sink as &mut Sink<'_>);
                let bitmaps = bitmaps.clone();
                let done =
                    scaling.picture((&frame, Some(&held)), (&settings, &process), bitmaps, to);
                assert!(done.is_ok());
            }
            let [mut on, over] = got;
            if bitmaps.is_empty() {
                assert!(size.is_none() || buffers.chroma() == Chroma::Planes);
                let [w, h] = settings.output.size.map(|side| side as usize);
                let pairs = on.split_off(w * h);
                on.extend(pairs.iter().step_by(2));
                on.extend(pairs.iter().skip(1).step_by(2));
            }
            assert!(on == over && !on.is_empty(), "{size:?}");
            pictures += 1;
            Ok(())
        };
        let mut decoder = pieria_h264::Decoder::new(&Limits::default());
        decoder.set_in_place(true);
        for nal in pieria_headers::nal::annex_b(&stream) {
            decoder.push(nal, &mut each).unwrap();
        }
        decoder.finish(&mut each).unwrap();
        assert!(pictures > 0);
    }
}

#[test]
fn scaling_alone_takes_threads_only_where_processors_are_many() {
    let of = |processors| scaling_alone(processors).get();
    assert_eq!([0, 1, 4, 7].map(of), [1; 4]);
    assert_eq!([8, 12, 16, 128].map(of), [2, 3, 4, 4]);
}

#[test]
fn scaling_pictures_made_whole_takes_two_threads_from_four_processors_on() {
    let of = |processors| scaling_whole(processors).get();
    assert_eq!([0, 1, 3].map(of), [1; 3]);
    assert_eq!([4, 7, 8, 12, 16, 128].map(of), [2, 2, 2, 3, 4, 4]);
}
