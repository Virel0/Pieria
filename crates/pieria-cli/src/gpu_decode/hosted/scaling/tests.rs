use pieria_gpu::picture::{Light, Process, SDR_WHITE, Transfer};

use super::*;

/// What `process` makes of a grey 10-bit picture of 16 by 16: its size and bytes, or the status.
fn made(scaling: &mut Scaling, process: &Process) -> Result<([u32; 2], Vec<u8>), u8> {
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
        .picture(&frame, &settings, &mut sink)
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
            colour: Colour::ToneMap {
                transfer: Transfer::Pq,
                light: Light::default(),
                target: SDR_WHITE,
            },
            ..eight
        },
        Process {
            size: Some([1, 1]),
            ..eight
        },
    ] {
        assert_eq!(made(&mut scaling, &process), Err(4), "{process:?}");
    }
}
