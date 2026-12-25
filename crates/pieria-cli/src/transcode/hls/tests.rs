use super::*;

#[test]
fn nanoseconds_become_ticks_rounded_to_the_nearest() {
    assert_eq!(ticks(41_708_333, 90_000), 3754);
    assert_eq!(ticks(-21_333_333, 48_000), -1024);
    assert_eq!(ticks(10_000_000_000, 48_000), 480_000);
    assert_eq!(ticks(5, 90_000), 0);
}

#[test]
fn the_audio_track_is_aac_counting_its_samples() {
    let audio = AudioSetup {
        config: [0x11, 0x90],
        sample_rate: 48_000,
        channels: 2,
        bit_rate: 192_000,
        described: None,
    };
    let track = audio_track(&audio).unwrap();
    assert_eq!((track.id, track.timescale), (2, 48_000));
    let SampleEntry::Audio {
        codec: AudioCodec::Mp4a { esds },
        channels,
        ..
    } = track.entry
    else {
        panic!("not mp4a");
    };
    assert_eq!(channels, 2);
    let parsed = pieria_headers::esds::parse_esds(&esds).unwrap();
    assert_eq!(parsed.decoder_specific_info, Some(vec![0x11, 0x90]));
}

#[test]
fn times_before_zero_dont_fit_a_fragment() {
    assert!(base(-1).is_err());
    assert_eq!(base(0).unwrap(), 0);
    assert!(duration(i64::from(u32::MAX) + 1).is_err());
    assert_eq!(duration(-5).unwrap(), 0);
}

#[test]
fn the_video_track_says_its_colour() {
    let video = VideoSetup {
        aspect: None,
        codec: VideoCodec::H265,
        size: [1920, 1080],
        colour: Some(([9, 16, 9], false)),
    };
    let track = video_track(video, vec![1, 2, 3]).unwrap();
    assert_eq!(track.extra.len(), 1);
    assert_eq!(&track.extra[0].kind, b"colr");
    // As ffmpeg writes limited BT.2020 PQ.
    assert_eq!(track.extra[0].body, b"nclx\x00\x09\x00\x10\x00\x09\x00");
    let unsaid = VideoSetup {
        aspect: None,
        colour: None,
        ..video
    };
    assert!(video_track(unsaid, vec![1]).unwrap().extra.is_empty());
}

#[test]
fn the_video_track_says_its_pixels_shape() {
    let video = VideoSetup {
        aspect: Some([64, 45]),
        codec: VideoCodec::H264,
        size: [600, 480],
        colour: Some(([1, 1, 1], false)),
    };
    let track = video_track(video, vec![1, 2, 3]).unwrap();
    let kinds: Vec<&[u8; 4]> = track.extra.iter().map(|e| &e.kind).collect();
    assert_eq!(kinds, [b"colr", b"pasp"]);
    assert_eq!(track.extra[1].body, [0, 0, 0, 64, 0, 0, 0, 45]);
}
