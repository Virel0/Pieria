use super::*;
use crate::celt::pvq::{pulses_plainly, v};

#[test]
fn the_index_is_the_inverse_of_the_decoders_walk() {
    // Every codeword of small codebooks, and its index, both ways.
    for n in 1..=6 {
        for k in 0..=6 {
            let total = v(n, k);
            for i in 0..total {
                let mut y = vec![0; n];
                pulses_plainly(&mut y, k, i);
                assert_eq!(index(&y), i, "n {n} k {k}");
            }
        }
    }
    // Larger ones, a stride through them.
    for (n, k) in [(16usize, 9usize), (32, 5), (8, 12), (176, 3)] {
        let total = v(n, k);
        let step = (total / 997).max(1);
        for i in (0..total).step_by(step as usize) {
            let mut y = vec![0; n];
            pulses_plainly(&mut y, k, i);
            assert_eq!(index(&y), i, "n {n} k {k}");
        }
    }
}

#[test]
fn the_search_places_every_pulse_on_the_signal() {
    // A vector with a few strong values gets its pulses there, with their signs, and the
    // codeword's index decodes back to it.
    let mut x = vec![0.01f32; 16];
    x[3] = 0.8;
    x[9] = -0.5;
    for k in [3, 7, 11] {
        let mut enc = Encoder::new(64);
        alg_quant(&mut enc, &mut x.clone(), k, 0, 1);
        let (frame, _) = enc.done();
        let mut rd = crate::range::RangeDecoder::new(&frame);
        let mut y = vec![0; 16];
        pulses_plainly(&mut y, k, rd.uint(v(16, k)));
        assert_eq!(y.iter().map(|v| v.unsigned_abs()).sum::<u32>(), k as u32);
        assert!(y[3] > 0 && y[9] < 0 && y[3] > -y[9], "{y:?}");
        assert!(
            y.iter()
                .enumerate()
                .all(|(i, &p)| p == 0 || i == 3 || i == 9),
            "{y:?}"
        );
    }
}
