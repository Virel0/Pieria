//! Tests for the stereo part.

use super::*;

/// A chunk of a stereo part: `nMin` 15 and 0, then every code `value`, through the escape
/// (`0011010011111`, then 3 bits n and the value in n + 1 bits).
fn part(value: u32) -> Vec<u8> {
    let mut bits: Vec<u8> = Vec::new();
    let mut put = |v: u32, n: u32| bits.extend((0..n).map(|i| (v >> i & 1) as u8));
    put(15, 4);
    put(0, 4);
    let n = 32 - value.max(1).leading_zeros();
    for _ in 0..64 {
        for b in "0011010011111".bytes() {
            put(u32::from(b - b'0'), 1);
        }
        put(n - 1, 3);
        put(value, n);
    }
    let mut out = vec![0u8; bits.len().div_ceil(8)];
    for (i, b) in bits.iter().enumerate() {
        out[i / 8] |= b << (i % 8);
    }
    out
}

/// Index 33, the last measured, gives known gains; 34, past it, a frame that doesn't match.
#[test]
fn indices_past_33_are_unknown() {
    for (value, known) in [(18, true), (19, false)] {
        let data = part(value);
        let grid = StereoGrid::read(&mut Clamped::new(&data, data.len())).unwrap();
        assert!(grid.applies);
        let mut gains = [[0.0; SAMPLES]; GROUPS];
        assert_eq!(Stereo::new().gains(Some(&grid), 0, &mut gains), known);
        assert!(Stereo::new().gains(Some(&grid), 1, &mut gains));
    }
}
