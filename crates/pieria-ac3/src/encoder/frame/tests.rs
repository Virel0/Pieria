use super::*;
use crate::Layout;
use crate::encoder::tests::audio;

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
    let span = |at: usize| -> Vec<f32> {
        (0..6)
            .flat_map(|c| samples[c * len + at..c * len + at + SPAN].to_vec())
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
