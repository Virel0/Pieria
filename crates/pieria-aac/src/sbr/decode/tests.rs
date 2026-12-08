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

/// Ranges the copies don't fill to the end, whose last subbands start empty each frame, and a
/// range that narrows while frames reach past 32 and leave gaps: nothing above the new end
/// plays once the last frame's reach is over.
#[test]
fn ranges_match_ffmpeg() {
    let (largest, peak) = against_ffmpeg(
        include_bytes!("../../../tests/files/sbr-decode-ranges.aac"),
        &include_bytes!("../../../tests/files/sbr-decode-ranges-ffmpeg.f32")[..],
    );
    assert!(peak > 0.1, "{peak}");
    assert!(largest < BOUND * peak, "{largest} of {peak}");
}

/// Header changes, frames without SBR data and refused frames, one after another: smoothing
/// turned off and on, headers moving the range while frames reach past 32 and leave gaps,
/// sinusoids and steps across time carried over them, a transient in the stream's first
/// slots, and frames refused while SBR is off or for a noise floor.
#[test]
fn transitions_match_ffmpeg() {
    let (largest, peak) = against_ffmpeg(
        include_bytes!("../../../tests/files/sbr-decode-transitions.aac"),
        &include_bytes!("../../../tests/files/sbr-decode-transitions-ffmpeg.f32")[..],
    );
    assert!(peak > 1.0, "{peak}");
    assert!(largest < BOUND * peak, "{largest} of {peak}");
}

/// Frames refused for a level or a noise floor below 0, and the frames stepping across time
/// from what they left: the resolution of the refused grid's last envelope, the rows written up
/// to the value refused and that value, in a single channel and in a coupled pair read channel
/// by channel.
#[test]
fn refused_values_match_ffmpeg() {
    for (stream, ffmpeg) in [
        (
            &include_bytes!("../../../tests/files/sbr-decode-refusals.aac")[..],
            &include_bytes!("../../../tests/files/sbr-decode-refusals-ffmpeg.f32")[..],
        ),
        (
            &include_bytes!("../../../tests/files/sbr-decode-refusals-pair.aac")[..],
            &include_bytes!("../../../tests/files/sbr-decode-refusals-pair-ffmpeg.f32")[..],
        ),
    ] {
        let (largest, peak) = against_ffmpeg(stream, ffmpeg);
        assert!(peak > 1.0, "{peak}");
        assert!(largest < BOUND * peak, "{largest} of {peak}");
    }
}

/// Levels past 2^29, in a single channel and in a coupled pair: the band takes the energy
/// floor, shared out by the balance in the pair.
#[test]
fn overflowing_levels_match_ffmpeg() {
    for (stream, ffmpeg) in [
        (
            &include_bytes!("../../../tests/files/sbr-decode-overflow.aac")[..],
            &include_bytes!("../../../tests/files/sbr-decode-overflow-ffmpeg.f32")[..],
        ),
        (
            &include_bytes!("../../../tests/files/sbr-decode-overflow-pair.aac")[..],
            &include_bytes!("../../../tests/files/sbr-decode-overflow-pair-ffmpeg.f32")[..],
        ),
    ] {
        let (largest, peak) = against_ffmpeg(stream, ffmpeg);
        assert!(peak > 0.01, "{peak}");
        assert!(largest < BOUND * peak, "{largest} of {peak}");
    }
}

/// One channel whose four noise bands step through every inverse filtering mode after every
/// other, chirp factors falling to 0 and back, over grids of every class, frames reaching
/// past 32 and gaps.
#[test]
fn inverse_filtering_matches_ffmpeg() {
    let (largest, peak) = against_ffmpeg(
        include_bytes!("../../../tests/files/sbr-decode-invf.aac"),
        &include_bytes!("../../../tests/files/sbr-decode-invf-ffmpeg.f32")[..],
    );
    assert!(peak > 0.1, "{peak}");
    assert!(largest < BOUND * peak, "{largest} of {peak}");
}

/// Inverse filtering across header changes: noise bands left out and brought back, frames
/// refused for their levels and for their grid, the range's start moving up, and a frame
/// without SBR data.
#[test]
fn inverse_filtering_across_changes_matches_ffmpeg() {
    let (largest, peak) = against_ffmpeg(
        include_bytes!("../../../tests/files/sbr-decode-invf-changes.aac"),
        &include_bytes!("../../../tests/files/sbr-decode-invf-changes-ffmpeg.f32")[..],
    );
    assert!(peak > 0.1, "{peak}");
    assert!(largest < BOUND * peak, "{largest} of {peak}");
}

/// Inverse filtering in a pair, coded apart (each channel its own modes) and coupled (one
/// set for both), with a refused coupled frame.
#[test]
fn inverse_filtering_in_a_pair_matches_ffmpeg() {
    let (largest, peak) = against_ffmpeg(
        include_bytes!("../../../tests/files/sbr-decode-invf-pair.aac"),
        &include_bytes!("../../../tests/files/sbr-decode-invf-pair-ffmpeg.f32")[..],
    );
    assert!(peak > 0.1, "{peak}");
    assert!(largest < BOUND * peak, "{largest} of {peak}");
}

/// Fill elements that end early, inside the modes, inside the grid, and in a pair right after
/// the last mode: ffmpeg reads on past them, and the modes and grids it reads count.
#[test]
fn data_ending_early_matches_ffmpeg() {
    for (stream, ffmpeg) in [
        (
            &include_bytes!("../../../tests/files/sbr-decode-invf-short.aac")[..],
            &include_bytes!("../../../tests/files/sbr-decode-invf-short-ffmpeg.f32")[..],
        ),
        (
            &include_bytes!("../../../tests/files/sbr-decode-invf-short-pair.aac")[..],
            &include_bytes!("../../../tests/files/sbr-decode-invf-short-pair-ffmpeg.f32")[..],
        ),
    ] {
        let (largest, peak) = against_ffmpeg(stream, ffmpeg);
        assert!(peak > 0.1, "{peak}");
        assert!(largest < BOUND * peak, "{largest} of {peak}");
    }
}

/// Source subbands that start in the frame's last slots, whose predictions come out just below
/// and just above the size ffmpeg drops them at; and a core so quiet that the prediction
/// needs more than 32-bit floats.
#[test]
fn extreme_predictions_match_ffmpeg() {
    for (stream, ffmpeg, least) in [
        (
            &include_bytes!("../../../tests/files/sbr-decode-invf-onset.aac")[..],
            &include_bytes!("../../../tests/files/sbr-decode-invf-onset-ffmpeg.f32")[..],
            0.1,
        ),
        (
            &include_bytes!("../../../tests/files/sbr-decode-invf-quiet.aac")[..],
            &include_bytes!("../../../tests/files/sbr-decode-invf-quiet-ffmpeg.f32")[..],
            1e-6,
        ),
    ] {
        let (largest, peak) = against_ffmpeg(stream, ffmpeg);
        assert!(peak > least, "{peak}");
        assert!(largest < BOUND * peak, "{largest} of {peak}");
    }
}

/// The fill elements' SBR data of `sbr-decode-mono.aac`'s frames, as the decoder keeps them.
fn mono_fills() -> Vec<Option<Vec<u8>>> {
    let data = include_bytes!("../../../tests/files/sbr-decode-mono.aac");
    let header = parse_adts(data).unwrap();
    let mut decoder = Decoder::new_sbr(header.sample_rate, header.channel_configuration).unwrap();
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (_, used) = decoder.decode_adts(&data[at..]).unwrap();
        let fill = decoder
            .sbr_data()
            .first()
            .map(|f| f.bytes[..f.len].to_vec());
        out.push(fill);
        at += used;
    }
    out
}

/// Bytes that aren't SBR data refuse the frame like any other refusal: SBR stays off until a
/// header, so the next frame's data, which has none, gives the core alone (here, silence).
#[test]
fn bytes_that_are_not_sbr_data_turn_sbr_off() {
    let fills = mono_fills();
    let (first, second) = (fills[0].as_deref(), fills[1].as_deref());
    assert!(first.is_some() && second.is_some());
    let core = vec![0.0f32; 1024];
    let mut out = vec![0.0f32; super::OUTPUT];
    let mut on = super::Element::new(6, false);
    on.frame(first, &core, &mut out);
    on.frame(second, &core, &mut out);
    assert!(
        out.iter().any(|v| *v != 0.0),
        "SBR's noise plays while it's on"
    );
    for refused in [&[][..], &[0x20, 0, 0][..]] {
        let mut element = super::Element::new(6, false);
        element.frame(first, &core, &mut out);
        element.frame(Some(refused), &core, &mut out);
        element.frame(second, &core, &mut out);
        assert!(out.iter().all(|v| *v == 0.0));
    }
}

/// The first channel's subbands of the last frame decoded, before synthesis, for other
/// modules' tests.
pub(crate) fn subbands(
    element: &super::Element,
) -> [[super::Complex; super::SUBBANDS]; super::SLOTS] {
    element.states[0].joined
}
