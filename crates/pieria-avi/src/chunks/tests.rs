#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::testing::{chunk, file, find, idx1, pcm, video};
use crate::{read, read_index};

fn stream(kind: StreamKind, sample_size: u32, start: u32) -> Stream {
    let data = file(&[video(b"XVID", 1, &[])], &[], &[]);
    let mut s = read(data.as_slice(), &Limits::default())
        .unwrap()
        .streams
        .remove(0);
    (s.kind, s.sample_size, s.start) = (kind, sample_size, start);
    s
}

#[test]
fn an_empty_video_chunk_takes_a_frames_time_and_an_empty_audio_chunk_none() {
    let mut v = Timeline::new(&stream(StreamKind::Video, 0, 0));
    let placed: Vec<_> = [5, 0, 7].map(|n| v.place(n)).into();
    assert_eq!(placed, [Some((0, 1)), Some((1, 1)), Some((2, 1))]);
    let mut a = Timeline::new(&stream(StreamKind::Audio, 0, 3));
    let placed: Vec<_> = [5, 0, 7].map(|n| a.place(n)).into();
    assert_eq!(placed, [Some((3, 1)), None, Some((4, 1))]);
}

#[test]
fn samples_of_a_set_size_are_counted_by_bytes() {
    let mut pcm = Timeline::new(&stream(StreamKind::Audio, 4, 0));
    let placed: Vec<_> = [4096, 2048, 6].map(|n| pcm.place(n)).into();
    assert_eq!(
        placed,
        [Some((0, 1024)), Some((1024, 512)), Some((1536, 1))]
    );
}

/// Two video frames, the second empty, and PCM between, with idx1.
fn two_streams() -> Vec<u8> {
    let data = [
        chunk(b"00dc", b"\0\0\x01\xB6\x00k"),
        chunk(b"01wb", &[1; 8]),
        chunk(b"00dc", b""),
        chunk(b"01wb", &[2; 4]),
        chunk(b"00dc", b"\0\0\x01\xB6\x40p"),
    ];
    let index = idx1(&[
        (b"00dc", 0x10, 4, 6),
        (b"01wb", 0x10, 18, 8),
        (b"00dc", 0, 34, 0),
        (b"01wb", 0x10, 42, 4),
        (b"00dc", 0, 54, 6),
    ]);
    file(&[video(b"XVID", 3, &[]), pcm(6)], &data, &[index])
}

fn chunks_of(data: &[u8], streams: &[usize], from: u64, scanned: bool) -> Vec<Chunk> {
    let avi = read(data, &Limits::default()).unwrap();
    let mut index = read_index(data, &avi, &Limits::default()).unwrap();
    if scanned {
        for e in index.streams.iter_mut().flatten() {
            e.keyframe = None;
        }
    }
    let mut out = Vec::new();
    each_chunk(data, &avi, &index, streams, from, &Limits::default(), |c| {
        out.push(c);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn reads_chunks_in_the_files_order_each_on_its_streams_clock() {
    let data = two_streams();
    let got: Vec<(usize, u64, u64, bool, usize)> = chunks_of(&data, &[0, 1], 0, false)
        .iter()
        .map(|c| (c.stream, c.time, c.duration, c.keyframe, c.data.len()))
        .collect();
    assert_eq!(
        got,
        [
            (0, 0, 1, true, 6),
            (1, 0, 4, true, 8),
            (1, 4, 2, true, 4),
            (0, 2, 1, false, 6)
        ]
    );
}

#[test]
fn starts_at_a_byte_with_earlier_chunks_still_counted() {
    let data = two_streams();
    let movi = find(&data, b"movi") as u64;
    let got: Vec<(usize, u64)> = chunks_of(&data, &[0, 1], movi + 42, false)
        .iter()
        .map(|c| (c.stream, c.time))
        .collect();
    assert_eq!(got, [(1, 4), (0, 2)]);
    let only_video = chunks_of(&data, &[0], 0, false);
    assert_eq!(only_video.len(), 2);
}

#[test]
fn tells_keyframes_from_the_data_without_an_index() {
    let data = two_streams();
    let keys: Vec<bool> = chunks_of(&data, &[0], 0, true)
        .iter()
        .map(|c| c.keyframe)
        .collect();
    assert_eq!(keys, [true, false]);
}

#[test]
fn refuses_a_stream_the_file_doesnt_have() {
    let data = two_streams();
    let avi = read(data.as_slice(), &Limits::default()).unwrap();
    let index = read_index(data.as_slice(), &avi, &Limits::default()).unwrap();
    let r = each_chunk(
        data.as_slice(),
        &avi,
        &index,
        &[2],
        0,
        &Limits::default(),
        |_| Ok(ControlFlow::Continue(())),
    );
    assert!(matches!(r, Err(Error::Invalid { .. })));
}

#[test]
fn video_counts_a_frame_a_chunk_whatever_its_sample_size() {
    let mut v = Timeline::new(&stream(StreamKind::Video, 1000, 0));
    let placed: Vec<_> = [600, 300, 2000].map(|n| v.place(n)).into();
    assert_eq!(placed, [Some((0, 1)), Some((1, 1)), Some((2, 1))]);
}
