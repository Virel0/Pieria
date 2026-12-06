use super::*;
use crate::encoder::tests::Noise;

/// 7.2.10 done the plain way: each shared bin's smallest, then one pass up and one down.
fn naive(raw: &[u8; BINS], end: usize, strategy: u8, lfe: bool) -> [u8; BINS] {
    let size = group_size(strategy).unwrap();
    let groups = if lfe { 2 } else { channel_groups(end, size) };
    let mut values = vec![raw[0].min(15)];
    for s in 0..3 * groups {
        let bins: Vec<u8> = (1 + s * size..1 + (s + 1) * size)
            .filter(|&b| b < end)
            .map(|b| raw[b])
            .collect();
        let v = bins
            .iter()
            .copied()
            .min()
            .unwrap_or(*values.last().unwrap());
        values.push(v);
    }
    for i in 1..values.len() {
        values[i] = values[i].min(values[i - 1] + 2);
    }
    for i in (0..values.len() - 1).rev() {
        values[i] = values[i].min(values[i + 1] + 2);
    }
    let mut out = [*values.last().unwrap(); BINS];
    out[0] = values[0];
    for (s, &v) in values.iter().enumerate().skip(1) {
        let bins = 1 + (s - 1) * size..(1 + s * size).min(BINS);
        out[bins].fill(v);
    }
    out
}

#[test]
fn shaping_matches_the_plain_way() {
    let mut noise = Noise::new(3);
    for round in 0..400 {
        let mut raw = [0u8; BINS];
        let mut e = 8i32;
        for r in raw.iter_mut() {
            // A walk with jumps, as real spectra have, and some silent bins.
            e = (e + (noise.next() * 6.0) as i32).clamp(0, 24);
            *r = if noise.next() > 0.9 { 24 } else { e as u8 };
        }
        let lfe = round % 7 == 0;
        let end = if lfe { 7 } else { 73 + 3 * (round % 61) };
        for strategy in if lfe { 1..=1 } else { 1..=3 } {
            let mut out = [0u8; BINS];
            let groups = shape(&raw, end, strategy, lfe, &mut out);
            let want = naive(&raw, end, strategy, lfe);
            assert_eq!(out[..end], want[..end], "{round} {strategy}");
            // Never above any block's own, and what the codes say is what was shaped.
            assert!(out[..end].iter().zip(&raw[..end]).all(|(o, r)| o <= r));
            let (first, codes) = codes(&out, strategy, groups);
            let size = group_size(strategy).unwrap();
            let mut e = i32::from(first);
            for (g, c) in codes.enumerate() {
                assert!(c <= 124);
                for (k, d) in [c / 25, c % 25 / 5, c % 5].into_iter().enumerate() {
                    e += i32::from(d) - 2;
                    let bin = 1 + (3 * g + k) * size;
                    if bin < end {
                        assert_eq!(e, i32::from(out[bin]));
                    }
                }
            }
            let mut values = [0u8; MAX_SLOTS];
            slots(&raw, end, strategy, lfe, &mut values);
            let sum: u32 = out[..end].iter().map(|&v| u32::from(v)).sum();
            assert_eq!(expanded_sum(&values, end, strategy), sum);
        }
    }
}

#[test]
fn extracts_leading_zeros() {
    let mut out = [0u8; 6];
    extract(&[0.75, -0.3, 0.0, 1.5, 1e-9, 2f32.powi(-24)], &mut out);
    assert_eq!(out, [0, 1, 24, 0, 24, 23]);
    extract(&[2f32.powi(-23) * 1.5], &mut out[..1]);
    assert_eq!(out[0], 22);
}
