#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use super::*;
use crate::testing::{PACKET, Payload, audio, data, file, header, packet, times, video};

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
fn parts_that_overlap_are_never_held_past_their_frames_size() {
    // Three parts of a frame of 8 bytes, none following the one before, that hold 9 with it.
    let packets: [&[Payload<'_>]; 3] = [
        &[(1, 0, 0, 8, 40, b"a")],
        &[(1, 0, 2, 8, 40, b"cdef"), (1, 0, 3, 8, 40, b"defg")],
        &[(1, 0, 1, 8, 40, b"b"), (1, 1, 0, 1, 80, b"h")],
    ];
    let found = frames(&packets, &[0], 0);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].data, b"h");
    // Parts of nothing take no room, and don't stand in a later one's way.
    let packets: [&[Payload<'_>]; 2] = [
        &[(1, 0, 0, 3, 40, b"a"), (1, 0, 2, 3, 40, b"")],
        &[(1, 0, 2, 3, 40, b"c"), (1, 0, 1, 3, 40, b"b")],
    ];
    assert_eq!(frames(&packets, &[0], 0)[0].data, b"abc");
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

#[test]
fn parts_after_the_first_can_come_in_any_order() {
    let one = |parts: &[Payload<'_>]| frames(&[parts], &[0], 0);
    let a: Payload<'_> = (1, 0, 0, 7, 40, b"abc");
    let b: Payload<'_> = (1, 0, 3, 7, 40, b"de");
    let c: Payload<'_> = (1, 0, 5, 7, 40, b"fg");
    assert_eq!(one(&[a, c, b])[0].data, b"abcdefg");
    // Not before the first, nor twice.
    assert!(one(&[b, a, c]).is_empty());
    assert!(one(&[a, b, b, c]).is_empty());
    assert!(one(&[a, c, c, b]).is_empty());
}

#[test]
fn packets_of_several_sizes_follow_each_other() {
    // Each says it takes 60, 70 and 100 bytes; what follows the first up to 65 is skipped.
    let mut packets = Vec::new();
    for (n, size) in [60u8, 70, 100].into_iter().enumerate() {
        let mut p = vec![0x20, 0x1D, size];
        p.extend([0; 6]);
        p.extend([1, n as u8, 0, 0, 0, 0, 8]);
        p.extend((u32::from(size) - 24).to_le_bytes());
        p.extend([0; 4]);
        p.resize(size.into(), b'a' + n as u8);
        p.resize(usize::from(size).max(65), 0xFF);
        packets.push(p);
    }
    let sizes = times(0, 1000, 2, (65, 100));
    let start = header(&[sizes, video(1, *b"WMV2", &[])]);
    let whole = [start.clone(), data(&packets)].concat();
    let found = walk(&whole, &[0], 0).unwrap();
    let first = start.len() as u64 + 50;
    let told: Vec<_> = found.iter().map(|f| (f.offset, f.data.len())).collect();
    assert_eq!(told, [(first, 36), (first + 65, 46), (first + 135, 76)]);
    // From a packet by its number, and with the last cut short.
    assert_eq!(walk(&whole, &[0], 2).unwrap(), found[2..]);
    let cut = &whole[..whole.len() - 1];
    assert_eq!(walk(cut, &[0], 0).unwrap(), found[..2]);
}

/// A source that counts the bytes read from it.
struct Counted<'a>(&'a [u8], std::sync::atomic::AtomicU64);

impl Source for Counted<'_> {
    fn size(&self) -> Option<u64> {
        self.0.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.0.read_at(offset, buf)?;
        self.1
            .fetch_add(read as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(read)
    }
}

#[test]
fn small_packets_dont_cost_as_much_as_the_largest() {
    // 4000 packets of 25 bytes in a file whose largest could take a million.
    let mut small = vec![0x20, 0x1D, 25];
    small.extend([0; 6]);
    small.extend([1, 0, 0, 0, 0, 0, 8, 1, 0, 0, 0, 0, 0, 0, 0, b'a']);
    let packets = vec![small; 4000];
    let sizes = times(0, 1000, 2, (0, 1_000_000));
    let bytes = [header(&[sizes, video(1, *b"WMV2", &[])]), data(&packets)].concat();
    let limits = Limits::default();
    let asf = crate::read(bytes.as_slice(), &limits).unwrap();
    let source = Counted(&bytes, 0.into());
    for from in [0, 3999] {
        let mut seen = 0;
        each_frame(&source, &asf, &[0], from, &limits, |_| {
            seen += 1;
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        assert_eq!(seen, 4000 - from);
    }
    let read = source.1.into_inner();
    assert!(read <= 20 * bytes.len() as u64, "{read}");
}

#[test]
fn a_frame_stored_in_rows_is_read_down_its_columns() {
    let spread = |rows, row, piece| Spread { rows, row, piece };
    let stored = b"abcdefghijkl".to_vec();
    assert_eq!(spread(3, 4, 2).gather(stored.clone()), b"abefijcdghkl");
    assert_eq!(spread(2, 6, 3).gather(stored.clone()), b"abcghidefjkl");
    // Of another size, or of rows that don't divide into pieces, it's left as it is.
    for other in [spread(3, 5, 1), spread(3, 4, 3), spread(3, 4, 0)] {
        assert_eq!(other.gather(stored.clone()), stored);
    }
}
