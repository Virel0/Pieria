use super::*;
use crate::celt::energy::laplace as decode_laplace;
use crate::range::RangeDecoder;

#[test]
fn the_laplace_coder_round_trips() {
    // Every value the model can code comes back; values past its tail are clamped to it and
    // the encoder says so.
    for (fs, decay) in [(72 << 7, 127 << 6), (8 << 7, 2 << 6), (120 << 7, 40 << 6)] {
        let mut enc = Encoder::new(4096);
        let mut sent = Vec::new();
        for v in -60..=60 {
            let mut value = v;
            laplace(&mut enc, &mut value, fs, decay);
            sent.push(value);
        }
        let (frame, _) = enc.done();
        let mut rd = RangeDecoder::new(&frame);
        for &v in &sent {
            assert_eq!(
                decode_laplace(&mut rd, fs, decay),
                v,
                "fs {fs} decay {decay}"
            );
        }
    }
}

#[test]
fn coarse_and_fine_energy_decode_to_what_was_kept() {
    // The decoder's coarse, fine and final steps read the energies the encoder kept.
    let mut e = [[0f32; BANDS]; 2];
    for (b, v) in e[0].iter_mut().enumerate() {
        *v = 8.0 - 0.4 * b as f32 + (b % 3) as f32 * 0.37;
    }
    e[1] = e[0].map(|v| v - 1.3);
    for intra_frame in [true, false] {
        let mut old = [[0f32; BANDS]; 2];
        if !intra_frame {
            old = e.map(|c| c.map(|v| v + 0.8));
        }
        let mut dec_old = old;
        let mut enc = Encoder::new(200);
        let c = Coarse {
            end: BANDS,
            channels: 2,
            lm: 3,
            budget: 1600,
            available: 200,
        };
        let mut error = [[0f32; BANDS]; 2];
        coarse(&mut enc, &c, &e, &mut old, &mut error);
        let fine_bits = [2; BANDS];
        fine(&mut enc, &mut old, &mut error, &fine_bits, (BANDS, 2));
        let (frame, range) = enc.done();
        let mut rd = RangeDecoder::new(&frame);
        let intra = rd.bit_logp(3);
        crate::celt::energy::coarse(&mut rd, &mut dec_old, (0, BANDS), intra, 2, 3);
        crate::celt::energy::fine(&mut rd, &mut dec_old, (0, BANDS), &fine_bits, 2);
        assert_eq!(dec_old, old);
        assert_eq!(rd.range(), range);
        for (a, b) in old.iter().flatten().zip(e.iter().flatten()) {
            assert!((a - b).abs() < 0.2, "{a} for {b}");
        }
    }
}
