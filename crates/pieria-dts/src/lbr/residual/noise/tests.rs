//! Tests for the noise generator's draws.

use super::*;

/// The draws one at a time, as the generator is defined.
fn one_by_one(mut state: u32, n: usize) -> (Vec<f32>, u32) {
    let mut out = Vec::new();
    for _ in 0..n {
        state = state.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT);
        out.push(state.cast_signed() as f32 / 2_147_483_648.0);
    }
    (out, state)
}

/// Runs of draws of every length up to 300 and the frame's 3,840, from several states, give the
/// values and the state that drawing one at a time gives, bit for bit; skipping them gives that
/// state.
#[test]
fn draws_in_lanes_are_draws_one_at_a_time() {
    for state in [1, 0, u32::MAX, 0x8000_0000, 123_456_789] {
        for n in (0..=300).chain([3840]) {
            let (want, end) = one_by_one(state, n);
            let mut got = vec![9.0; n];
            assert_eq!(fill(state, &mut got), end, "{state} {n}");
            assert_eq!(
                got.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                want.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
            );
            assert_eq!(skip(state, n), end);
        }
    }
}
