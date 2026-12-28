use super::*;

fn video(pts: i64, dts: i64, keyframe: bool) -> Packet {
    Packet {
        role: Role::Video,
        pts,
        dts,
        duration: Some(40),
        keyframe,
        data: vec![0],
    }
}

fn audio(at: i64) -> Packet {
    Packet {
        role: Role::Audio,
        pts: at,
        dts: at,
        duration: None,
        keyframe: true,
        data: vec![1],
    }
}

fn times(frames: &[Frame]) -> Vec<(i64, u64)> {
    frames.iter().map(|f| (f.dts, f.duration)).collect()
}

#[test]
fn splits_at_keyframes_and_gives_each_frame_its_duration() {
    let mut chunker = Chunker::new();
    let mut out = Vec::new();
    for (segment, p) in [
        (0, video(0, -80, true)),
        (0, audio(-21)),
        (0, video(80, -40, false)),
        (0, audio(0)),
        (0, video(40, 0, false)),
        (1, video(120, 40, true)),
        (1, audio(21)),
        (1, video(200, 80, false)),
    ] {
        out.extend(chunker.push(segment, p));
    }
    // The first chunk is complete once both tracks have moved past it.
    assert_eq!(out.len(), 1);
    out.extend(chunker.finish());
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].segment, 0);
    assert_eq!(times(&out[0].video), [(-80, 40), (-40, 40), (0, 40)]);
    assert_eq!(times(&out[0].audio), [(-21, 21), (0, 21)]);
    assert_eq!(out[1].segment, 1);
    // The last video frame lasts as the file says; the last audio frame as the one before it.
    assert_eq!(times(&out[1].video), [(40, 40), (80, 40)]);
    assert_eq!(times(&out[1].audio), [(21, 21)]);
}

#[test]
fn puts_audio_before_the_first_keyframe_in_its_chunk_and_starts_one_for_a_new_segment() {
    // As ffmpeg's first chunk holds the audio decoded before the first keyframe.
    let mut chunker = Chunker::new();
    let mut out = Vec::new();
    out.extend(chunker.push(0, audio(-21)));
    out.extend(chunker.push(0, video(0, 0, true)));
    out.extend(chunker.push(0, video(40, 40, true)));
    out.extend(chunker.push(1, audio(500)));
    out.extend(chunker.finish());
    let shape: Vec<(usize, usize, usize)> = out
        .iter()
        .map(|c| (c.segment, c.video.len(), c.audio.len()))
        .collect();
    assert_eq!(shape, [(0, 1, 1), (0, 1, 0), (1, 0, 1)]);
}

#[test]
fn a_chunks_last_frame_lasts_as_the_file_says() {
    // Video frames 42 ms apart that the file says last 41 ms (its DefaultDuration in whole
    // milliseconds): inside a chunk each lasts up to the next, and the chunk's last lasts 41,
    // as in ffmpeg's fMP4 fragments.
    let frame = |pts: i64, keyframe: bool| Packet {
        duration: Some(41),
        ..video(pts, pts, keyframe)
    };
    let mut chunker = Chunker::new();
    let mut out = Vec::new();
    for p in [
        frame(0, true),
        frame(42, false),
        frame(84, true),
        frame(126, false),
    ] {
        out.extend(chunker.push(0, p));
    }
    out.extend(chunker.finish());
    assert_eq!(times(&out[0].video), [(0, 42), (42, 41)]);
    assert_eq!(times(&out[1].video), [(84, 42), (126, 41)]);
}

#[test]
fn a_chunk_isnt_held_for_a_track_that_stopped() {
    let ms = Clock { timescale: 1000 };
    let mut held = Chunker::new();
    let mut chunker = Chunker::new().waiting_at_most(2, (ms, Some(ms)));
    let (mut kept, mut out) = (0, Vec::new());
    for p in [audio(0), audio(21)] {
        held.push(0, p.clone());
        chunker.push(0, p);
    }
    for at in (0..10_000).step_by(1000) {
        kept += held.push(0, video(at, at, true)).len();
        out.extend(chunker.push(0, video(at, at, true)));
    }
    assert_eq!(kept, 0, "without, every one waits");
    assert_eq!(out.len(), 9, "all but the newest");
    // The last frame of sound lasts as long as the one before.
    assert_eq!(times(&out[0].audio), [(0, 21), (21, 21)]);
}

#[test]
fn sound_that_goes_on_alone_isnt_held_to_the_end() {
    let ms = Clock { timescale: 1000 };
    let mut chunker = Chunker::new().waiting_at_most(2, (ms, Some(ms)));
    let mut out = chunker.push(0, video(0, 0, true));
    let mut most = 0;
    for at in (0..600_000).step_by(100) {
        out.extend(chunker.push(0, audio(at)));
        let held = chunker.open.iter().map(|(_, c)| c.audio.len()).sum();
        most = most.max(held);
    }
    assert!((600..610).contains(&most), "about a minute's: {most}");
    out.extend(chunker.finish());
    assert_eq!(out.iter().map(|c| c.audio.len()).sum::<usize>(), 6000);
    assert_eq!(out[0].video.len(), 1);
    assert!(out[1..].iter().all(|c| c.video.is_empty()));
    // With video all along, a chunk is as long as its keyframe's pictures.
    let mut chunker = Chunker::new().waiting_at_most(2, (ms, Some(ms)));
    let mut out = Vec::new();
    for at in (0..200_000).step_by(100) {
        out.extend(chunker.push(0, video(at, at, at == 0)));
        out.extend(chunker.push(0, audio(at)));
    }
    out.extend(chunker.finish());
    assert_eq!(out.len(), 1);
}
