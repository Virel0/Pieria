use crate::Decoder;
use pieria_headers::aac::parse_adts;

/// Decodes a crafted stream whole with SBR on, every channel's samples one after the other.
fn decode(data: &[u8]) -> Vec<f32> {
    let header = parse_adts(data).unwrap();
    let mut decoder = Decoder::new_sbr(header.sample_rate, header.channel_configuration).unwrap();
    let mut channels = vec![Vec::new(); usize::from(header.channel_configuration)];
    let mut at = 0;
    while at < data.len() {
        let (block, used) = decoder.decode_adts(&data[at..]).unwrap();
        assert_eq!(block.sample_rate, 2 * header.sample_rate);
        for (c, out) in channels.iter_mut().enumerate() {
            out.extend_from_slice(block.channel(c).unwrap());
        }
        at += used;
    }
    channels.concat()
}

/// The largest difference from ffmpeg's output for the same stream, written by
/// `sbr_decode_measure.py`, and that output's peak.
fn against_ffmpeg(stream: &[u8], ffmpeg: &[u8]) -> (f32, f32) {
    let ours = decode(stream);
    let want: Vec<f32> = ffmpeg
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    assert_eq!(ours.len(), want.len());
    let peak = want.iter().fold(0.0f32, |p, v| p.max(v.abs()));
    let largest = ours
        .iter()
        .zip(&want)
        .fold(0.0f32, |d, (a, b)| d.max((a - b).abs()));
    (largest, peak)
}

/// Every sample within this share of the peak: the streams measured 4.6e-6 at most.
const BOUND: f32 = 1e-5;

/// One channel through every grid class, the pointer's cases, sinusoids starting and
/// stopping, steps across time and resolution, gains held by the cap, header changes, a frame
/// without SBR data, a refused frame and the header that brings SBR back.
#[test]
fn a_channel_matches_ffmpeg() {
    let (largest, peak) = against_ffmpeg(
        include_bytes!("../../../tests/files/sbr-decode-mono.aac"),
        &include_bytes!("../../../tests/files/sbr-decode-mono-ffmpeg.f32")[..],
    );
    assert!(peak > 1.0, "{peak}");
    assert!(largest < BOUND * peak, "{largest} of {peak}");
}

/// A pair coded apart, each channel its own grids, pointers and sinusoids.
#[test]
fn a_pair_matches_ffmpeg() {
    let (largest, peak) = against_ffmpeg(
        include_bytes!("../../../tests/files/sbr-decode-pair.aac"),
        &include_bytes!("../../../tests/files/sbr-decode-pair-ffmpeg.f32")[..],
    );
    assert!(peak > 0.1, "{peak}");
    assert!(largest < BOUND * peak, "{largest} of {peak}");
}

/// A coupled pair: levels and noise floors shared out by balances.
#[test]
fn a_coupled_pair_matches_ffmpeg() {
    let (largest, peak) = against_ffmpeg(
        include_bytes!("../../../tests/files/sbr-decode-coupled.aac"),
        &include_bytes!("../../../tests/files/sbr-decode-coupled-ffmpeg.f32")[..],
    );
    assert!(peak > 0.1, "{peak}");
    assert!(largest < BOUND * peak, "{largest} of {peak}");
}
