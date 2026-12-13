use super::*;
use crate::celt::tables::EBANDS;

/// A frame of one channel's normalized bands at 20 ms whose spreading score puts the first
/// `peaky` of the 13 bands that count (8 and up) at 2 and the rest at 1: half of each band's
/// values well under its mean energy, and the other half high.
fn bands(peaky: usize) -> Vec<f32> {
    let mut x = vec![1.0f32; FRAME];
    for b in 8..BANDS {
        let (from, to) = (
            usize::from(EBANDS[b] as u16) << LM,
            usize::from(EBANDS[b + 1] as u16) << LM,
        );
        let n = to - from;
        let low = if b - 8 < peaky { 0.03 } else { 0.1 };
        for v in &mut x[from..from + n / 2] {
            *v = (low / n as f32).sqrt();
        }
    }
    x
}

#[test]
fn the_spreading_holds_its_decision_near_a_threshold() {
    // Frames alternating 3 and 0 bands of the higher score sit near the line between normal
    // and light spreading: judged against the frame before's decision, light holds; judged
    // against normal each time, as the reference's encoder resets it, it flips every frame.
    let mut e = CeltEncoder::new(1);
    let frame = Frame {
        silence: false,
        transient: false,
        prefilter: (MIN_PERIOD, 0.0, 0),
        pf_on: false,
        amps: [[0.0; BANDS]; 2],
        log_e: [[0.0; BANDS]; 2],
    };
    let budget = Budget {
        compressed: MAX_BYTES,
        available: MAX_BYTES as i32,
        effective: 400,
        total_bits: MAX_BYTES as i32 * 8,
        vbr_rate: 25_600,
    };
    let silent = vec![0.0f32; FRAME];
    let decisions: Vec<u32> = (0..12)
        .map(|i| {
            let x = bands(if i % 2 == 0 { 3 } else { 0 });
            let mut enc = Encoder::new(MAX_BYTES);
            e.spread(&mut enc, &frame, &budget, [&x, &silent])
        })
        .collect();
    assert!(
        decisions.iter().all(|&d| d == analysis::SPREAD_LIGHT),
        "{decisions:?}"
    );
}
