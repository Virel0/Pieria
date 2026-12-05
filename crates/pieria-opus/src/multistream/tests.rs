use pieria_headers::opus::ChannelMapping;

use super::*;

fn config(family: u8, channels: u8, mapping: Option<(u8, u8, Vec<u8>)>) -> OpusConfig {
    OpusConfig {
        channels,
        pre_skip: 0,
        input_sample_rate: 48_000,
        output_gain: 0,
        mapping_family: family,
        mapping: mapping.map(|(streams, coupled, map)| ChannelMapping {
            streams,
            coupled,
            map,
        }),
    }
}

/// A silent 20 ms CELT frame, fullband, stereo or mono.
fn silent(stereo: bool) -> [u8; 3] {
    [(31 << 3) | if stereo { 4 } else { 0 }, 0xff, 0xff]
}

#[test]
fn maps_streams_to_channels() {
    // One stereo stream and one mono stream for four channels, the third silenced.
    let mut decoder =
        StreamDecoder::new(&config(255, 4, Some((2, 1, vec![2, 0, 255, 1])))).unwrap();
    // The first stream is self-delimited: its frame's length (2) after the TOC.
    let s = silent(true);
    let m = silent(false);
    let packet = [s[0], 2, s[1], s[2], m[0], m[1], m[2]];
    let block = decoder.decode(&packet).unwrap();
    assert_eq!((block.channels, block.len), (4, 960));
}

#[test]
fn streams_must_last_as_long() {
    let mut decoder = StreamDecoder::new(&config(1, 3, Some((2, 1, vec![0, 2, 1])))).unwrap();
    // A 20 ms stereo frame, then a 10 ms mono one.
    let packet = [(31 << 3) | 4, 2, 0xff, 0xff, 30 << 3, 0xff, 0xff];
    assert!(decoder.decode(&packet).is_err());
    // A first stream not self-delimited runs into the second.
    assert!(decoder.decode(&[(31 << 3) | 4, 0xff, 0xff]).is_err());
}

#[test]
fn places_each_decoded_channel() {
    let mut out = vec![0.0; 3 * 2];
    let samples = [1.0, 2.0, 3.0, 4.0];
    let stereo = FloatBlock {
        sample_rate: 48_000,
        channels: 2,
        len: 2,
        samples: &samples,
    };
    // Output 0 is the stereo stream's right, output 1 its left, output 2 the mono stream.
    place(&mut out, &[1, 0, 2], 1, 0, &stereo);
    assert_eq!(out, [3.0, 4.0, 1.0, 2.0, 0.0, 0.0]);
    let mono = FloatBlock {
        sample_rate: 48_000,
        channels: 1,
        len: 2,
        samples: &samples[..2],
    };
    place(&mut out, &[1, 0, 2], 1, 1, &mono);
    assert_eq!(out[4..], [1.0, 2.0]);
}

#[test]
fn ambisonics_are_unsupported() {
    assert!(StreamDecoder::new(&config(2, 4, Some((4, 0, vec![0, 1, 2, 3])))).is_err());
    assert!(StreamDecoder::new(&config(0, 2, None)).is_ok());
}

#[test]
fn concealing_keeps_every_channel() {
    let mut decoder =
        StreamDecoder::new(&config(1, 6, Some((4, 2, vec![0, 4, 1, 2, 3, 5])))).unwrap();
    let block = decoder.conceal(480);
    assert_eq!((block.channels, block.len), (6, 480));
    assert!(block.samples.iter().all(|&s| s == 0.0));
}
