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
