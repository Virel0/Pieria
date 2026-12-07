use super::*;

/// The first frames of a Matroska file of AAC at 48 kHz, one frame per PES packet, as stored
/// (milliseconds), and the times ffmpeg's MPEG-TS copy gave them, less its 1.4 s.
const STORED_MS: [i64; 12] = [-21, 0, 21, 43, 64, 85, 107, 128, 149, 171, 192, 213];
const FFMPEG: [i64; 12] = [
    -1890, 30, 1935, 3855, 5775, 7695, 9615, 11535, 13455, 15375, 17295, 19215,
];

#[test]
fn counts_aac_frames_in_samples_as_ffmpeg_does() {
    let mut times = SampleTimes::new(1000, Some(48_000), Some(1024));
    let got: Vec<i64> = STORED_MS.iter().map(|&t| times.next(t)).collect();
    assert_eq!(got, FFMPEG);
}

#[test]
fn keeps_stored_times_without_a_frame_size_or_rate() {
    for (rate, frame) in [
        (None, Some(1024)),
        (Some(48_000), None),
        (Some(0), Some(1024)),
    ] {
        let mut times = SampleTimes::new(1000, rate, frame);
        let got: Vec<i64> = STORED_MS.iter().map(|&t| times.next(t)).collect();
        let stored: Vec<i64> = STORED_MS.iter().map(|t| t * 90).collect();
        assert_eq!(got, stored, "{rate:?} {frame:?}");
    }
}

#[test]
fn moves_a_frame_a_little_off_to_the_bound_and_takes_the_stored_time_further_off() {
    // 48 kHz in milliseconds: a stored time covers 48 samples, ±24. ffmpeg moved frames
    // expected 32 samples outside that (56 from the stored time) to the bound, and gave frames
    // expected 80 outside (104) their stored time.
    let expect = |stored_ms: i64| {
        let mut times = SampleTimes::new(1000, Some(48_000), Some(1024));
        times.next(0);
        times.next(stored_ms)
    };
    // Expected at 1,024 samples, 21.33 ms.
    assert_eq!(
        expect(21),
        1024 * 90_000 / 48_000,
        "within the stored time's bounds"
    );
    // Stored 22 ms is 1,056 samples: expected 32 below, 8 past the bound at 1,032.
    assert_eq!(expect(22), 1032 * 90_000 / 48_000);
    // Stored 23 ms is 1,104 samples, bounds 1,080 to 1,128: expected 56 below the bound.
    assert_eq!(expect(23), 23 * 90);
    // Stored 20 ms is 960 samples, bounds 936 to 984: expected 40 past, moved to the bound.
    assert_eq!(expect(20), 984 * 90_000 / 48_000);
    // Stored 19 ms, bounds 888 to 936: expected 88 past, beyond a width of 48.
    assert_eq!(expect(19), 19 * 90);
}

#[test]
fn counting_starts_again_from_a_stored_time_taken() {
    let mut times = SampleTimes::new(1000, Some(48_000), Some(1024));
    // A gap: 500 ms where 21 ms was expected; the frame after it is counted from 500 ms.
    let got: Vec<i64> = [0, 500, 521, 543].iter().map(|&t| times.next(t)).collect();
    assert_eq!(got, [0, 45_000, 46_920, 48_840]);
}

#[test]
fn a_track_counting_samples_moves_a_frame_a_sample_at_most() {
    // MP4 at 44.1 kHz whose times were rounded through milliseconds: a frame stored a sample
    // after where the one before ends stays where it's expected.
    let mut times = SampleTimes::new(44_100, Some(44_100), Some(1024));
    let got: Vec<i64> = [0, 1024, 2049, 3080]
        .iter()
        .map(|&t| times.next(t))
        .collect();
    let ticks = |s: i64| rescale(s, 44_100, 90_000);
    assert_eq!(got, [ticks(0), ticks(1024), ticks(2048), ticks(3080)]);
}

#[test]
fn counts_on_a_clock_holding_both_milliseconds_and_samples() {
    assert_eq!(counted_clock(1000, Some((44_100, 1024))), Some(441_000));
    assert_eq!(counted_clock(1000, Some((48_000, 1024))), Some(48_000));
    assert_eq!(counted_clock(48_000, Some((48_000, 1024))), Some(48_000));
    assert_eq!(counted_clock(1000, None), None);
    // No such clock fits 32 bits.
    assert_eq!(counted_clock(4_000_000_007, Some((44_100, 1024))), None);
}

#[test]
fn counts_a_copys_audio_on_the_counted_clock_and_keeps_its_stored_decode_time() {
    // AAC at 44.1 kHz in milliseconds: -23 ms keeps its stored time, -1,014.3 samples on a
    // clock of 441,000 ticks; the frame stored at 0 is counted 1,024 samples on, at 10, while
    // its decode time stays 0, which places it among the segments.
    let mut counted = Counted::new(1000, (44_100, 1024)).unwrap();
    let packet = |pts: i64| Packet {
        role: crate::Role::Audio,
        pts,
        dts: pts,
        duration: Some(23),
        keyframe: true,
        data: Vec::new(),
    };
    let mut times = |pts: i64| {
        let mut p = packet(pts);
        counted.count(&mut p);
        (p.pts, p.dts, p.duration)
    };
    assert_eq!(times(-23), (-10_143, -10_143, Some(10_143)));
    assert_eq!(times(0), (100, 0, Some(10_143)));
    // Kept: moved onto the clock, uncounted.
    let mut p = packet(23);
    counted.keep(&mut p);
    assert_eq!((p.pts, p.dts), (10_143, 10_143));
}

#[test]
fn expects_the_first_frame_at_zero() {
    // AAC at 44.1 kHz stored at 1 ms: the samples that round to it start at 22 (0.4989 ms), and
    // 0 lies within one width of them, so ffmpeg writes it there, 45 ticks; at 2 ms it doesn't.
    let first = |stored_ms: i64| SampleTimes::new(1000, Some(44_100), Some(1024)).next(stored_ms);
    assert_eq!(first(1), 45);
    assert_eq!(first(2), 180);
    assert_eq!(first(0), 0);
    assert_eq!(first(-23), -2070);
}
