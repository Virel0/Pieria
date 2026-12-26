use pieria_gpu::picture::burn::Coding;
use pieria_gpu::picture::{Light, Process, SDR_WHITE, Transfer};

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
        .picture(&frame, (&settings, process), bitmaps, &mut sink)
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
