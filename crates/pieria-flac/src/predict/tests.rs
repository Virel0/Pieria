use super::*;

/// Pseudo-random numbers in −2^(bits−1) to 2^(bits−1).
fn noise(n: usize, bits: u32, seed: u64) -> Vec<i64> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (x >> (64 - bits)) as i64 - (1 << (bits - 1))
        })
        .collect()
}

#[test]
fn every_lpc_order_matches_the_sum_written_out() {
    for order in 1..=32 {
        let coefficients: Vec<i32> = noise(order, 15, order as u64)
            .iter()
            .map(|&c| c as i32)
            .collect();
        let shift = (order % 16) as u32;
        // Residuals small enough that samples stay within 33 bits.
        let residual = noise(200, 20, 99 + order as u64);
        let mut want = residual.clone();
        for i in order..want.len() {
            let p: i64 = (0..order)
                .map(|j| i64::from(coefficients[j]) * want[i - order + j])
                .sum();
            want[i] += p >> shift;
            want[i] = want[i].clamp(-(1 << 32), (1 << 32) - 1);
        }
        // Rebuild residuals that give exactly `want`, clamping included.
        let mut out = want.clone();
        for i in order..out.len() {
            let p: i64 = (0..order)
                .map(|j| i64::from(coefficients[j]) * want[i - order + j])
                .sum();
            out[i] = want[i] - (p >> shift);
        }
        lpc(&mut out, &coefficients, shift, 33, Range::new(33, 0)).unwrap();
        assert_eq!(out, want, "order {order}");
    }
}

#[test]
fn a_sample_outside_the_range_stops_prediction() {
    // Coefficients are oldest sample's first: 50 + 28 fits 8 bits, 100 + 28 doesn't.
    let mut out = vec![100i32, 50, 28];
    assert!(lpc(&mut out, &[0, 1], 0, 8, Range::new(8, 7)).is_ok());
    let mut out = vec![100i32, 50, 28];
    assert_eq!(
        lpc(&mut out, &[1, 0], 0, 8, Range::new(8, 7)),
        Err(Error::Invalid {
            at: 7,
            what: "a predicted sample outside its subframe's bit depth",
        })
    );
    let mut out = vec![-128i32, 0, -1];
    assert!(fixed(&mut out, 1, Range::new(8, 0)).is_err());
}
