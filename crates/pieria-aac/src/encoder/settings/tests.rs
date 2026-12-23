use super::*;
use pieria_headers::aac::{parse_adts, parse_audio_specific_config};

#[test]
fn the_setup_and_headers_read_back() {
    for &rate in &RATES {
        for channels in [1u8, 2, 3, 5, 6] {
            let s = Settings::new(rate, channels);
            s.check().unwrap();
            let config = parse_audio_specific_config(&s.audio_specific_config()).unwrap();
            assert_eq!(config.object_type, 2);
            assert_eq!(config.sample_rate, rate);
            assert_eq!(config.channels, Some(channels));
            let header = parse_adts(&s.adts_header(300)).unwrap();
            assert_eq!(header.sample_rate, rate);
            assert_eq!(header.channel_configuration, channels);
            assert_eq!(header.frame_length, 300);
            assert_eq!(header.object_type, 2);
        }
    }
}

#[test]
fn defaults_are_ffmpegs_and_bad_settings_are_refused() {
    assert_eq!(Settings::new(44100, 1).rate, Rate::Average(69_000));
    assert_eq!(Settings::new(48000, 2).rate, Rate::Average(128_000));
    assert_eq!(Settings::new(48000, 6).rate, Rate::Average(341_000));
    assert!(Settings::new(44000, 2).check().is_err());
    assert!(Settings::new(44100, 4).check().is_err());
    let mut s = Settings::new(8000, 2);
    s.rate = Rate::Constant(100_000);
    assert!(s.check().is_err());
    s.rate = Rate::Constant(15_000);
    assert!(s.check().is_err());
    s.rate = Rate::Quality(10);
    assert!(s.check().is_err());
}

#[test]
fn frames_add_up_to_the_bit_rate() {
    let mut s = Settings::new(44100, 2);
    s.rate = Rate::Constant(128_000);
    let total: u64 = (0..441).map(|i| u64::from(s.frame_bits(i))).sum();
    // 441 frames of 1024 samples: 10.24 s.
    assert_eq!(total, 441 * 1024 * 128_000 / 44100);
}

#[test]
fn the_bandwidth_grows_with_the_bit_rate() {
    let at = |kbps: u32, rate: u32| {
        let mut s = Settings::new(rate, 2);
        s.rate = Rate::Average(kbps * 1000);
        s.bandwidth()
    };
    assert!(at(64, 44100) < at(96, 44100));
    assert!(at(96, 44100) < at(128, 44100));
    assert_eq!(at(320, 44100), 0.95 * 22050.0);
    assert_eq!(at(64, 16000), 0.95 * 8000.0);
}

#[test]
fn eight_channels_use_configuration_twelve_when_the_container_allows_it() {
    for &rate in &RATES {
        let settings = Settings::new(rate, 8);
        settings.check().unwrap();
        let asc = parse_audio_specific_config(&settings.audio_specific_config()).unwrap();
        assert_eq!(
            (asc.object_type, asc.channel_configuration, asc.channels),
            (2, 12, Some(8))
        );
        assert_eq!(asc.sample_rate, rate);
        let adts = parse_adts(&settings.adts_header(300)).unwrap();
        assert_eq!((adts.channel_configuration, adts.channels), (7, Some(8)));
        assert_eq!(adts.sample_rate, rate);
        assert_eq!(adts.frame_length, 300);
    }
}
