use super::*;
use crate::Layout;
use crate::encoder::tests::{Noise, audio, decode, encode, snr};
use crate::{Decoder, Options};

/// A frame's bytes come from its own samples alone: an encoder that made other frames first
/// makes the same bytes as a new one.
#[test]
fn a_frame_depends_on_its_samples_alone() {
    let layout = Layout {
        acmod: 7,
        lfe: true,
    };
    let mut settings = Settings::new(Kind::Ac3, 44_100, layout);
    settings.bit_rate = 384_000;
    let samples = audio(layout, 3 * SPAN, 44_100, 2);
    let len = 3 * SPAN;
    let span = |at: usize| -> Vec<&[f32]> {
        (0..6)
            .map(|c| &samples[c * len + at..c * len + at + SPAN])
            .collect()
    };
    let mut used = FrameEncoder::new(settings);
    let mut frames = Vec::new();
    for (index, at) in [0, 1000, 4000, 300].into_iter().enumerate() {
        frames.push(used.encode(&span(at), index as u64, Vec::new()).unwrap());
    }
    for (index, at) in [0, 1000, 4000, 300].into_iter().enumerate() {
        let fresh = FrameEncoder::new(settings).encode(&span(at), index as u64, Vec::new());
        assert_eq!(fresh.unwrap(), frames[index]);
    }
}

/// Planar audio of `channels` channels whose channel `c` is `gains[c]` times one shared high
/// tone mix (5.5 to 14 kHz) plus `own` times noise of its own.
fn shared_high(len: usize, gains: &[f32], own: f32) -> Vec<f32> {
    let mut noise = Noise::new(9);
    let mut out = Vec::with_capacity(len * gains.len());
    for &g in gains {
        for i in 0..len {
            let t = i as f32 / 48_000.0;
            let tones: f32 = [5_500.0, 7_300.0, 9_100.0, 11_000.0, 14_000.0]
                .iter()
                .map(|f| (std::f32::consts::TAU * f * t).sin())
                .sum();
            out.push(g * 0.1 * tones + own * noise.next());
        }
    }
    out
}

/// The coupling of one frame of `samples` (planar, for `layout`), whose frame must decode.
fn coupling_of(layout: Layout, kind: Kind, bit_rate: u32, samples: &[f32]) -> Coupling {
    let mut settings = Settings::new(kind, 48_000, layout);
    settings.bit_rate = bit_rate;
    let len = samples.len() / layout.channels();
    let span: Vec<&[f32]> = samples.chunks_exact(len).map(|c| &c[..SPAN]).collect();
    let mut encoder = FrameEncoder::new(settings);
    let frame = encoder.encode(&span, 0, Vec::new()).unwrap();
    Decoder::new(Options::default()).decode(&frame).unwrap();
    encoder.a.cpl.clone()
}

/// Channels that share their high bands are coupled from the lowest sub-band, those that don't
/// aren't, and a right channel that is the left one turned over gets phase flags.
#[test]
fn couples_channels_that_share_their_high_bands() {
    let stereo = Layout {
        acmod: 2,
        lfe: false,
    };
    for kind in [Kind::Ac3, Kind::Eac3] {
        let shared = coupling_of(stereo, kind, 192_000, &shared_high(SPAN, &[1.0, 0.5], 0.0));
        assert!(
            shared.in_use && shared.channels[..2] == [true, true],
            "{kind:?}"
        );
        assert_eq!(shared.range.begin, coupling::LOWEST);
        assert!(!shared.phase_in_use);
        let turned = coupling_of(stereo, kind, 192_000, &shared_high(SPAN, &[1.0, -0.5], 0.0));
        assert!(turned.in_use && turned.phase_in_use);
        let bands = turned.range.band_count();
        assert!(turned.phase[..bands].iter().all(|&p| p));
        let apart = coupling_of(stereo, kind, 192_000, &shared_high(SPAN, &[0.0, 0.0], 0.3));
        assert!(!apart.in_use);
    }
}

/// A channel that switches to short blocks where the others don't stays out of coupling.
#[test]
fn a_switching_channel_stays_out() {
    let layout = Layout {
        acmod: 7,
        lfe: true,
    };
    let mut samples = shared_high(SPAN, &[1.0, 0.02, 0.6, 0.4, 0.2, 0.0], 0.0);
    // A burst in the centre channel, in block 3's new samples.
    for (i, s) in samples[SPAN + LOOKBACK + 4 * BLOCK..][..64]
        .iter_mut()
        .enumerate()
    {
        *s = if i % 2 == 0 { 0.9 } else { -0.9 };
    }
    let mut settings = Settings::new(Kind::Eac3, 48_000, layout);
    settings.bit_rate = 448_000;
    let span: Vec<&[f32]> = samples
        .as_chunks::<SPAN>()
        .0
        .iter()
        .map(|c| &c[..])
        .collect();
    let mut encoder = FrameEncoder::new(settings);
    encoder.encode(&span, 0, Vec::new()).unwrap();
    assert_eq!(
        encoder.a.blksw[1],
        [false, false, false, true, false, false]
    );
    assert!(
        encoder
            .a
            .blksw
            .iter()
            .enumerate()
            .all(|(ch, s)| ch == 1 || !s.contains(&true))
    );
    let c = &encoder.a.cpl;
    assert!(c.in_use);
    assert_eq!(c.channels, [true, false, true, true, true]);
}

/// Coupled streams decode back to what was coded: a left channel and a right channel at half
/// its level, then turned over, come back above 25 dB SNR in both kinds, every frame coupled.
#[test]
fn coupled_streams_decode_to_their_input() {
    let stereo = Layout {
        acmod: 2,
        lfe: false,
    };
    for kind in [Kind::Ac3, Kind::Eac3] {
        for gains in [[1.0, 0.5], [1.0, -0.5]] {
            let mut s = Settings::new(kind, 48_000, stereo);
            s.bit_rate = 192_000;
            let len = 8 * crate::decoder::FRAME_SAMPLES;
            let samples = shared_high(len, &gains, 0.0);
            let decoded = decode(&s, &encode(s, &samples, len, len));
            let snr = snr(&samples, len, &decoded);
            assert!(snr > 25.0, "{kind:?} {gains:?}: {snr}");
        }
    }
}
