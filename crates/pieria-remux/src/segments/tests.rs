use super::*;

const MS: Clock = Clock { timescale: 1000 };

fn video(pts: i64, dts: i64, keyframe: bool) -> Packet {
    Packet {
        role: Role::Video,
        pts,
        dts,
        duration: None,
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

fn run(segmenter: &mut Segmenter, packets: Vec<Packet>) -> Vec<(usize, Role, i64)> {
    let mut out = Vec::new();
    for p in packets {
        out.extend(segmenter.push(p));
    }
    out.extend(segmenter.finish());
    out.into_iter().map(|(s, p)| (s, p.role, p.dts)).collect()
}

#[test]
fn splits_at_each_starts_keyframe_with_audio_by_decode_time() {
    let mut s = Segmenter::new(vec![0, 2000], 0, (MS, Some(MS)));
    let got = run(
        &mut s,
        vec![
            audio(-21),
            video(0, -83, true),
            video(1000, 917, true),
            audio(1900),
            audio(1990),
            video(2000, 1917, true),
            video(2042, 1958, false),
        ],
    );
    assert_eq!(
        got,
        [
            (0, Role::Video, -83),
            (0, Role::Audio, -21),
            (0, Role::Video, 917),
            // Decoded before the keyframe at 2 s (decoded at 1917 ms): the first segment.
            (0, Role::Audio, 1900),
            (1, Role::Video, 1917),
            (1, Role::Video, 1958),
            // Shown before 2 s but decoded after the keyframe: the second.
            (1, Role::Audio, 1990),
        ]
    );
}

#[test]
fn a_copy_from_a_later_segment_drops_what_comes_before_its_keyframe() {
    let mut s = Segmenter::new(vec![0, 2000, 4000], 1, (MS, Some(MS)));
    let got = run(
        &mut s,
        vec![
            audio(1880),
            video(2000, 1917, true),
            audio(1990),
            video(2042, 1958, false),
            video(4000, 3917, true),
            audio(3950),
        ],
    );
    assert_eq!(
        got,
        [
            (1, Role::Video, 1917),
            (1, Role::Video, 1958),
            (1, Role::Audio, 1990),
            (2, Role::Video, 3917),
            (2, Role::Audio, 3950),
        ]
    );
}

#[test]
fn compares_times_across_clocks_and_copies_video_alone() {
    // Audio at 48 kHz against video in milliseconds: 1 s is 48000 ticks.
    let khz48 = Clock { timescale: 48_000 };
    let mut s = Segmenter::new(vec![0, 1000], 0, (MS, Some(khz48)));
    let got = run(
        &mut s,
        vec![
            video(0, 0, true),
            audio(47_000),
            video(1000, 1000, true),
            audio(48_000),
        ],
    );
    assert_eq!(
        got,
        [
            (0, Role::Video, 0),
            (0, Role::Audio, 47_000),
            (1, Role::Video, 1000),
            (1, Role::Audio, 48_000),
        ]
    );
    let mut alone = Segmenter::new(vec![0, 40], 0, (MS, None));
    let got = run(&mut alone, vec![video(0, 0, true), video(40, 40, true)]);
    assert_eq!(got, [(0, Role::Video, 0), (1, Role::Video, 40)]);
}

#[test]
fn video_isnt_held_for_audio_once_it_has_ended() {
    let mut s = Segmenter::new(vec![0], 0, (MS, Some(MS)));
    assert!(
        s.push(video(0, 0, true)).is_empty(),
        "audio may come before"
    );
    assert_eq!(s.push(audio(10)).len(), 1);
    assert!(s.push(video(40, 40, false)).len() == 1, "the audio at 10");
    assert_eq!(s.end_audio().len(), 1, "the video that waited");
    assert_eq!(s.push(video(80, 80, false)).len(), 1, "and what follows");
}

#[test]
fn a_track_waits_only_so_long_for_one_that_stops() {
    let mut s = Segmenter::new(vec![0, 4000], 0, (MS, Some(MS))).waiting_at_most(2);
    let mut placed = Vec::new();
    s.push(audio(0));
    for at in (0..8000).step_by(500) {
        let got = s.push(video(at, at, at % 4000 == 0));
        placed.push(got.len());
    }
    // The first picture and the sound beside it go on. The next five fill 2 s, and each one after
    // lets the first of them go.
    assert_eq!(placed[..7], [1, 1, 0, 0, 0, 0, 1]);
    assert!(placed[7..].iter().all(|&n| n == 1), "{placed:?}");
    // Sound that comes back takes its place after what went on.
    assert!(!s.push(audio(7900)).is_empty());
    assert!(s.reached_last());
}
