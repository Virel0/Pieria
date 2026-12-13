use super::*;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn reads_melete_s_levelling() {
    let o = options(&args(&[
        "in.mp4",
        "out.mp4",
        "--gain",
        "-9.07",
        "--true-peak",
        "-2",
    ]))
    .unwrap();
    assert!((o.gain - 10f64.powf(-9.07 / 20.0)).abs() < 1e-12);
    assert!((o.ceiling - 10f64.powf(-0.1)).abs() < 1e-12);
    // Melete's defaults: AAC at 256 kbit/s, 48 kHz.
    assert_eq!((o.bit_rate, o.rate), (256_000, 48_000));
    let o = options(&args(&[
        "in.mp4",
        "out.mp4",
        "--gain",
        "3",
        "--true-peak",
        "-1",
        "--bitrate",
        "192",
        "--rate",
        "44100",
    ]))
    .unwrap();
    assert_eq!((o.bit_rate, o.rate), (192_000, 44_100));
}

#[test]
fn lays_chunks_out_by_time() {
    // Video at 1,000 ticks a second, a sample every 0.4 s; sound at 1,024 Hz, a frame a second.
    let video = video::Video {
        setup: Some(TrackSetup {
            id: 1,
            timescale: 1000,
            language: None,
            entry: pieria_fmp4::SampleEntry::Video {
                width: 16,
                height: 16,
                codec: pieria_fmp4::VideoCodec::Avc { config: vec![1] },
            },
            extra: Vec::new(),
        }),
        offsets: vec![0; 6],
        sizes: vec![10; 6],
        durations: vec![400; 6],
        composition: vec![0; 6],
        sync: vec![true; 6],
        times: vec![0, 400, 800, 1200, 1600, 2000],
        skip: 0,
        delay: 0,
    };
    let plan = layout::Plan::new(&video, &[5, 5, 5], 1024);
    let (v, a) = plan.offsets(100);
    // Video 0-0.8 s (3 samples), sound at 0 and 1 s, video 1.2-2.0 s, sound at 2 s.
    assert_eq!(v, [(100, 3), (140, 3)]);
    assert_eq!(a, [(130, 1), (135, 1), (170, 1)]);
}

#[test]
fn the_movie_box_settles_after_each_track_grows() {
    // A box of 96 bytes that grows by 4 a track as the samples move past a limit: the first
    // track's once they start at 96, the second's at 100. Four builds settle it at 104.
    let build = |at: u64| -> Result<Vec<u8>, Failure> {
        let grown = usize::from(at >= 96) + usize::from(at >= 100);
        Ok(vec![0; 96 + 4 * grown])
    };
    assert_eq!(settle(2, 0, build).unwrap().len(), 104);
    // One that never settles is refused.
    let mut n = 0;
    let growing = |_: u64| -> Result<Vec<u8>, Failure> {
        n += 4;
        Ok(vec![0; n])
    };
    assert!(settle(2, 0, growing).is_err());
}
