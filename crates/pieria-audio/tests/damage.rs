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
