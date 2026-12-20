//! The noise generator's draws (`MULTIPLIER` and `INCREMENT`), run several at a time: `n` draws
//! take the state `s` to `aₙ · s + cₙ` modulo 2^32, so lanes holding the states of consecutive
//! draws each move on by as many draws as there are lanes in one step, with the same integers a
//! draw at a time gives.

use super::{INCREMENT, MULTIPLIER};

/// Draws made side by side.
const LANES: usize = 8;
/// What [`LANES`] draws do to the state.
const STEP: (u32, u32) = jump(LANES);

/// What `n` draws do to the state: `(a, c)` such that it becomes `a · state + c`, modulo 2^32.
const fn jump(mut n: usize) -> (u32, u32) {
    let (mut a, mut c) = (1u32, 0u32);
    // What 2^k draws do, from k = 0 on.
    let (mut m, mut i) = (MULTIPLIER, INCREMENT);
    while n > 0 {
        if n & 1 == 1 {
            (a, c) = (a.wrapping_mul(m), c.wrapping_mul(m).wrapping_add(i));
        }
        (m, i) = (m.wrapping_mul(m), i.wrapping_mul(m).wrapping_add(i));
        n >>= 1;
    }
    (a, c)
}

/// One draw from `state`.
const fn next(state: u32) -> u32 {
    state.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT)
}

/// A state's value: the state as a signed 32-bit number over 2^31.
fn value(state: u32) -> f32 {
    state.cast_signed() as f32 / 2_147_483_648.0
}

/// The state after `n` draws from `state`, whose values aren't kept.
pub(super) fn skip(state: u32, n: usize) -> u32 {
    let (a, c) = jump(n);
    state.wrapping_mul(a).wrapping_add(c)
}

/// Puts the values of as many draws from `state` as `out` holds into it, in order, and gives
/// the state after the last.
pub(super) fn fill(mut state: u32, out: &mut [f32]) -> u32 {
    let (blocks, rest) = out.as_chunks_mut::<LANES>();
    if !blocks.is_empty() {
        let mut lanes = [0u32; LANES];
        let mut s = state;
        for lane in &mut lanes {
            s = next(s);
            *lane = s;
        }
        let (a, c) = STEP;
        for block in blocks.iter_mut() {
            for (v, &lane) in block.iter_mut().zip(&lanes) {
                *v = value(lane);
            }
            state = lanes[LANES - 1];
            for lane in &mut lanes {
                *lane = lane.wrapping_mul(a).wrapping_add(c);
            }
        }
    }
    for v in rest {
        state = next(state);
        *v = value(state);
    }
    state
}

#[cfg(test)]
mod tests;
