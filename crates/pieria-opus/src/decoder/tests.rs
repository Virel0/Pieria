use super::*;

#[test]
fn takes_one_or_two_channels() {
    assert!(Decoder::new(0).is_err());
    assert!(Decoder::new(3).is_err());
    assert!(Decoder::new(1).is_ok());
}

#[test]
fn a_code_3_packet_decodes_every_frame() {
    // Two silent CELT frames of 10 ms, fullband stereo, equal lengths.
    let mut decoder = Decoder::new(2).unwrap();
    let block = decoder
        .decode(&[(30 << 3) | 4 | 3, 2, 0xff, 0xff, 0xff, 0xff])
        .unwrap();
    assert_eq!(
        (block.sample_rate, block.channels, block.len),
        (48_000, 2, 960)
    );
    assert!(block.samples.iter().all(|&s| s == 0.0));
}

#[test]
fn concealing_before_any_packet_gives_silence() {
    let mut decoder = Decoder::new(1).unwrap();
    let block = decoder.conceal(100);
    assert_eq!(block.len, 120);
    assert!(block.samples.iter().all(|&s| s == 0.0));
    assert_eq!(decoder.conceal(10_000).len, MAX_PACKET_SAMPLES);
}

#[test]
fn concealing_after_celt_fades_out() {
    let mut decoder = Decoder::new(2).unwrap();
    decoder
        .decode(&[(31 << 3) | 4, 0x5a, 0x13, 0x77, 0x01, 0xe0, 0x42])
        .unwrap();
    let block = decoder.conceal(960);
    assert_eq!(block.len, 960);
    assert!(block.samples.iter().all(|s| s.is_finite()));
}

#[test]
fn a_broken_packet_is_an_error() {
    let mut decoder = Decoder::new(2).unwrap();
    assert!(decoder.decode(&[]).is_err());
    assert!(decoder.decode(&[0xfb, 0]).is_err());
}

#[test]
fn the_end_band_follows_the_bandwidth() {
    assert_eq!(end_band(Bandwidth::Narrow), 13);
    assert_eq!(end_band(Bandwidth::Wide), 17);
    assert_eq!(end_band(Bandwidth::SuperWide), 19);
    assert_eq!(end_band(Bandwidth::Full), 21);
}
