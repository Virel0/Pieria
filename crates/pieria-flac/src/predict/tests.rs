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

#[test]
fn two_channels_side_by_side_match_each_alone() {
    // Every pair of orders, with coefficients and samples that keep the sums within 32 bits
    // or not, and channels of different depths and shifts.
    let (mut tried, mut compared) = (0, 0);
    for (oa, ob) in (1..=32).flat_map(|a| [(a, 33 - a), (a, a), (a, 1 + a % 7)]) {
        for (depth, precision) in [(16, 12), (17, 15), (24, 15), (32, 15)] {
            tried += 1;
            let seed = (oa * 33 + ob) as u64 + u64::from(depth);
            let coefficients = |order: usize, s: u64| -> Vec<i32> {
                noise(order, precision, s)
                    .iter()
                    .map(|&c| c as i32)
                    .collect()
            };
            let (ca, cb) = (coefficients(oa, seed), coefficients(ob, seed + 1));
            // Shifts that keep predictions near the samples' size, so residuals fit 32 bits.
            let (sa, sb) = (
                precision + 6 - (oa % 4) as u32,
                precision + 5 - (ob % 3) as u32,
            );
            // Residuals from samples within the depth, so that prediction succeeds.
            let residuals = |c: &[i32], shift: u32, s: u64| -> Option<Vec<i32>> {
                let x: Vec<i64> = noise(300, depth.min(29), s);
                let mut r = x.clone();
                for i in c.len()..x.len() {
                    let p: i64 = (0..c.len())
                        .map(|j| i64::from(c[j]) * x[i - c.len() + j])
                        .sum();
                    r[i] = x[i] - (p >> shift);
                }
                r.iter().map(|&v| i32::try_from(v).ok()).collect()
            };
            let (Some(ra), Some(rb)) = (residuals(&ca, sa, seed + 2), residuals(&cb, sb, seed + 3))
            else {
                continue;
            };
            let lpc_of = |c: &'static [i32], shift| Lpc {
                coefficients: c,
                shift,
                depth,
                range: Range::new(depth, 5),
            };
            let (ca, cb): (&'static [i32], &'static [i32]) =
                (Vec::leak(ca.clone()), Vec::leak(cb.clone()));
            let (mut a, mut b) = (ra.clone(), rb.clone());
            lpc_pair(&mut a, &lpc_of(ca, sa), &mut b, &lpc_of(cb, sb)).unwrap();
            let (mut want_a, mut want_b) = (ra, rb);
            lpc(&mut want_a, ca, sa, depth, Range::new(depth, 5)).unwrap();
            lpc(&mut want_b, cb, sb, depth, Range::new(depth, 5)).unwrap();
            assert_eq!((a, b), (want_a, want_b), "orders {oa} {ob}, depth {depth}");
            compared += 1;
        }
    }
    // Nearly every case has residuals within 32 bits.
    assert!(compared * 10 > tried * 9, "{compared} of {tried}");
}

#[test]
fn a_sample_outside_the_range_stops_a_pair() {
    let near = Lpc {
        coefficients: &[1, 0],
        shift: 0,
        depth: 8,
        range: Range::new(8, 3),
    };
    let fine = Lpc {
        coefficients: &[0, 1],
        ..near
    };
    // 100 + 28 doesn't fit 8 bits, at the 9th sample of the first channel.
    let mut a = vec![0i32; 12];
    a[6] = 100;
    a[8] = 28;
    let mut b = vec![1i32; 12];
    assert_eq!(
        lpc_pair(&mut a, &near, &mut b, &fine),
        Err(Error::Invalid {
            at: 3,
            what: "a predicted sample outside its subframe's bit depth",
        })
    );
}
