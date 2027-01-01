//! Damage near the end of a raw stream, which loses the frames it's in and no more.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_audio::each_block;
use pieria_core::Limits;
use pieria_headers::aac::parse_adts;

fn samples(data: &[u8]) -> u64 {
    each_block(data, None, &Limits::default(), |_, _| {
        Ok(ControlFlow::Continue(()))
    })
    .unwrap()
    .samples
}

#[test]
fn a_frame_that_reads_past_its_own_end_doesnt_end_the_stream() {
    let clean = include_bytes!("files/aac.aac");
    let mut starts = vec![0];
    while let Some(frame) = clean
        .get(starts[starts.len() - 1]..)
        .filter(|f| !f.is_empty())
    {
        starts.push(starts[starts.len() - 1] + parse_adts(frame).unwrap().frame_length);
    }
    let whole = samples(clean);
    assert_eq!(whole, (starts.len() as u64 - 1) * 1024);
    for (n, frame) in starts.windows(2).enumerate().skip(1) {
        // Escape codes that ask for ever more bits, from places all through the frame.
        for at in (frame[0] + 12..frame[1] - 4).step_by(61) {
            let mut damaged = clean.to_vec();
            damaged[at..frame[1]].fill(0xFF);
            let kept = samples(&damaged);
            assert!(
                whole - kept <= 1024,
                "frame {n} damaged from {at}: {kept} of {whole}"
            );
        }
    }
}

#[test]
fn each_run_of_frames_that_dont_decode_is_one_break() {
    let clean = include_bytes!("files/ac3.ac3");
    let frame = pieria_headers::ac3::parse_syncframe(clean).unwrap().size();
    let breaks = |frames: &[usize]| {
        let mut data = clean.to_vec();
        for n in frames {
            // The header is kept, so that the frame is found and its checksum fails.
            data[n * frame + 40..n * frame + 60].fill(0xA5);
        }
        each_block(data.as_slice(), None, &Limits::default(), |_, _| {
            Ok(ControlFlow::Continue(()))
        })
        .unwrap()
        .breaks
    };
    assert_eq!(breaks(&[]), 0);
    assert_eq!(breaks(&[3]), 1);
    assert_eq!(breaks(&[3, 4]), 1, "one run");
    assert_eq!(breaks(&[3, 5]), 2);
    // Before the first that decodes, it may be where the decoder started.
    assert_eq!(breaks(&[0, 1]), 0);
}

#[test]
fn a_break_with_no_sound_after_it_is_told_from_one_that_has() {
    let clean = include_bytes!("files/ac3.ac3");
    let frame = pieria_headers::ac3::parse_syncframe(clean).unwrap().size();
    let last = clean.len() / frame - 1;
    for (damaged, breaks, ends_broken) in [
        (&[][..], 0, false),
        (&[3], 1, false),
        (&[3, last], 2, true),
        (&[last - 1, last], 1, true),
    ] {
        let mut data = clean.to_vec();
        for n in damaged {
            data[n * frame + 40..n * frame + 60].fill(0xA5);
        }
        let decoded = each_block(data.as_slice(), None, &Limits::default(), |_, _| {
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        assert_eq!((decoded.breaks, decoded.ends_broken), (breaks, ends_broken));
    }
}
