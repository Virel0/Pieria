#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use super::*;
use crate::testing::{PACKET, Payload, audio, file, packet, video};

/// The frames of streams `streams`, from packet `from`, of a file of a video stream numbered 1 and
/// an audio stream numbered 2.
fn frames(packets: &[&[Payload<'_>]], streams: &[usize], from: u64) -> Vec<Frame> {
    let packets: Vec<Vec<u8>> = packets.iter().map(|p| packet(p)).collect();
    let bytes = file(&[video(1, *b"WMV2", &[]), audio(2)], &packets);
    walk(&bytes, streams, from).unwrap()
}

fn walk(bytes: &[u8], streams: &[usize], from: u64) -> Result<Vec<Frame>, Error> {
    let limits = Limits::default();
    let asf = crate::read(bytes, &limits)?;
    let mut out = Vec::new();
    each_frame(bytes, &asf, streams, from, &limits, |f| {
        out.push(f);
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(out)
}

#[test]
fn a_frame_is_put_together_from_its_packets() {
    let packets: [&[Payload<'_>]; 3] = [
        &[(0x81, 0, 0, 7, 40, b"abc")],
        &[(2, 0, 0, 2, 41, b"xy"), (0x81, 0, 3, 7, 40, b"de")],
        &[(0x81, 0, 5, 7, 40, b"fg"), (1, 1, 0, 1, 80, b"h")],
    ];
    let found = frames(&packets, &[0, 1], 0);
    let told: Vec<_> = found
        .iter()
        .map(|f| (f.stream, f.time, f.keyframe, f.data.as_slice()))
        .collect();
    // In the order they end; audio is always a keyframe.
    let expected: [(usize, i64, bool, &[u8]); 3] = [
        (1, 41, true, b"xy"),
        (0, 40, true, b"abcdefg"),
        (0, 80, false, b"h"),
    ];
    assert_eq!(told, expected);
    // Each where the packet it starts in is.
    let first = found[1].offset;
    assert_eq!(found[0].offset, first + PACKET as u64);
    assert_eq!(found[2].offset, first + 2 * PACKET as u64);
    // One stream alone, and from the middle, where the first frame's start is behind.
    assert_eq!(frames(&packets, &[1], 0).len(), 1);
    assert_eq!(frames(&packets, &[0, 1], 1).len(), 2);
}

#[test]
fn a_frame_missing_a_part_is_left_out() {
    // The part from byte 3 is lost: the next begins at 5, or belongs to another frame, or is more
    // than the frame has.
    for bad in [
        (1, 0, 5, 7, 40, &b"fg"[..]),
        (1, 1, 3, 7, 40, b"defg"),
        (1, 0, 3, 7, 40, b"defgh"),
        (1, 0, 3, 8, 40, b"defg"),
    ] {
        let packets: [&[Payload<'_>]; 3] = [
            &[(1, 0, 0, 7, 40, b"abc")],
            &[bad],
            &[(1, 2, 0, 1, 80, b"h")],
        ];
        let found = frames(&packets, &[0], 0);
        assert_eq!(found.len(), 1, "{bad:?}");
        assert_eq!(found[0].data, b"h");
    }
}

#[test]
fn a_file_cut_short_gives_the_frames_it_holds() {
    let packets = [
        packet(&[(1, 0, 0, 1, 0, b"a")]),
        packet(&[(1, 1, 0, 1, 40, b"b")]),
    ];
    let whole = file(&[video(1, *b"WMV2", &[]), audio(2)], &packets);
    assert_eq!(walk(&whole, &[0], 0).unwrap().len(), 2);
    let cut = &whole[..whole.len() - 1];
    assert_eq!(walk(cut, &[0], 0).unwrap().len(), 1);
}

#[test]
fn a_caller_can_stop_and_must_name_streams_the_file_has() {
    let packets = [packet(&[(1, 0, 0, 1, 0, b"a"), (1, 1, 0, 1, 40, b"b")])];
    let bytes = file(&[video(1, *b"WMV2", &[])], &packets);
    let limits = Limits::default();
    let asf = crate::read(bytes.as_slice(), &limits).unwrap();
    let mut seen = 0;
    each_frame(bytes.as_slice(), &asf, &[0], 0, &limits, |_| {
        seen += 1;
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!(seen, 1);
    assert!(matches!(walk(&bytes, &[1], 0), Err(Error::Invalid { .. })));
}

#[test]
fn a_frame_larger_than_the_limits_is_refused() {
    let packets = [packet(&[(1, 0, 0, u32::MAX, 0, b"a")])];
    let bytes = file(&[video(1, *b"WMV2", &[])], &packets);
    assert!(matches!(walk(&bytes, &[0], 0), Err(Error::TooLarge { .. })));
}
