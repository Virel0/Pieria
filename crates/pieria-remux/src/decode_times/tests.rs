use super::*;

/// Presentation times in decode order of a Matroska H.264 file at 24 fps with B-frames held
/// back 2 frames, in milliseconds, and the decode times ffmpeg's MPEG-TS copy gave them, back in
/// milliseconds after taking off its 1.4 s offset.
const PTS: [i64; 12] = [0, 167, 83, 42, 125, 333, 250, 208, 292, 500, 417, 375];
const FFMPEG_DTS: [i64; 12] = [-83, -42, 0, 42, 83, 125, 167, 208, 250, 292, 333, 375];

#[test]
fn matches_ffmpegs_decode_times_for_matroska_video() {
    // 1000/24 ms a frame.
    let mut times = DecodeTimes::new(2, 1000, 24);
    let mut got = Vec::new();
    for (i, pts) in PTS.iter().enumerate() {
        got.extend(times.push(*pts, i));
    }
    got.extend(times.finish());
    let order: Vec<usize> = got.iter().map(|(_, i)| *i).collect();
    assert_eq!(order, (0..12).collect::<Vec<_>>());
    let dts: Vec<i64> = got.iter().map(|(d, _)| *d).collect();
    assert_eq!(dts, FFMPEG_DTS);
}

#[test]
fn matches_ffmpegs_fmp4_copy_of_hevc() {
    // The same pattern in HEVC: ffmpeg works the times out in the file's milliseconds and
    // writes them in ticks of 1/16000 s, 16 to the millisecond, 10 s on.
    let pts = [0, 167, 83, 42, 125, 333, 250, 208];
    let ffmpeg: [i64; 8] = [
        158_672, 159_328, 160_000, 160_672, 161_328, 162_000, 162_672, 163_328,
    ];
    let mut times = DecodeTimes::new(2, 1000, 24);
    let mut got = Vec::new();
    for p in pts {
        got.extend(times.push(p, ()));
    }
    got.extend(times.finish());
    let dts: Vec<i64> = got.iter().map(|(d, ())| 160_000 + d * 16).collect();
    assert_eq!(dts, ffmpeg);
}

#[test]
fn holds_back_exactly_as_many_frames_as_asked() {
    let mut times = DecodeTimes::new(1, 10, 1);
    assert!(times.push(0, 'a').is_empty());
    assert_eq!(times.push(20, 'b'), [(-10, 'a'), (0, 'b')]);
    assert_eq!(times.push(10, 'c'), [(10, 'c')]);
    assert!(times.finish().is_empty());
    // A stream shorter than the frames held back still gets its times at the end.
    let mut short = DecodeTimes::new(3, 10, 1);
    assert!(short.push(5, 'x').is_empty());
    assert_eq!(short.finish(), [(-25, 'x')]);
    // Without reordering, a frame's decode time is its own presentation time.
    let mut plain = DecodeTimes::new(0, 10, 1);
    assert_eq!(plain.push(5, ()), [(5, ())]);
}
