//! Finding attacks, where short blocks keep the quantization noise from spreading back before a
//! sudden rise (pre-echo). The signal's first difference stresses its high frequencies, where
//! attacks show and steady low notes don't; an attack is a run of 64 samples with ten times the
//! energy of the most in the four runs before it.

/// Samples in a run.
const RUN: usize = 64;
/// How many times the energy of the runs before a run must have to be an attack.
const RISE: f32 = 10.0;
/// Runs quieter than this aren't attacks: about -70 dB below full scale per sample.
const FLOOR: f32 = RUN as f32 * 1e-7;
/// Where the runs checked for block g start and end, from its granule's first new sample.
const FROM: isize = -320;
const TO: isize = 256;
/// The runs before the first checked that it is compared with.
const BEFORE_RUNS: usize = 4;

/// Samples before a granule's first new sample `attack` reads.
pub(crate) const BEFORE: usize = (-FROM) as usize + BEFORE_RUNS * RUN + 1;
/// Samples after a granule's first new sample `attack` reads.
pub(crate) const AFTER: usize = TO as usize;

/// Whether the block whose granule's first new sample is `pcm[at]` holds an attack: a rise
/// in the region whose noise its long window would spread back. `pcm` must hold [`BEFORE`]
/// samples before `at` and [`AFTER`] from it.
pub(crate) fn attack(pcm: &[f32], at: usize) -> bool {
    // The sample before the first run, which its first difference takes.
    let Some(start) = at.checked_sub(BEFORE) else {
        return false;
    };
    let runs = (BEFORE - 1 + AFTER) / RUN;
    let Some(span) = pcm.get(start..start + runs * RUN + 1) else {
        return false;
    };
    let mut energy = [0.0f32; 16];
    for (i, e) in energy.iter_mut().take(runs).enumerate() {
        let run = span.get(i * RUN..i * RUN + RUN + 1).unwrap_or_default();
        *e = run
            .windows(2)
            .map(|w| match w {
                [a, b] => (b - a) * (b - a),
                _ => 0.0,
            })
            .sum();
    }
    let energy = energy.get(..runs).unwrap_or_default();
    energy.windows(BEFORE_RUNS + 1).any(|w| {
        let (before, now) = w.split_at(BEFORE_RUNS);
        let e = now.first().copied().unwrap_or(0.0);
        let most = before.iter().copied().fold(0.0f32, f32::max);
        e > FLOOR && e > RISE * most
    })
}

/// Which blocks are short, from `wanted` (the blocks with attacks) for blocks g - 2 to g + 2:
/// block g, and a block between two that are.
fn short(wanted: &[bool; 5], g: usize) -> bool {
    let at = |i: usize| wanted.get(i).copied().unwrap_or(false);
    at(g) || (at(g - 1) && at(g + 1))
}

/// Block g's type from whether blocks g - 2 to g + 2 have attacks: short (2) where it has one
/// or lies between two; start (1) before a short block, stop (3) after one, long (0) otherwise.
/// A block can't be both start and stop, as a long block between two short ones is short.
pub(crate) fn block_type(wanted: &[bool; 5]) -> u8 {
    match (short(wanted, 1), short(wanted, 2), short(wanted, 3)) {
        (_, true, _) => 2,
        (false, false, true) => 1,
        (true, false, false) => 3,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_after_quiet_is_an_attack_and_a_steady_tone_isnt() {
        let tone: Vec<f32> = (0..4000).map(|n| 0.5 * (n as f32 * 0.05).sin()).collect();
        assert!(!attack(&tone, 2000));
        let mut click = vec![0.001f32; 4000];
        click[2100] = 0.8;
        assert!(attack(&click, 2000));
        // Too far after the block's region.
        assert!(!attack(&click, 1700));
        // Too short of history: none.
        assert!(!attack(&click, 100));
    }

    #[test]
    fn block_types_frame_short_blocks_with_start_and_stop() {
        let types: Vec<u8> = [
            [false, false, false, true, false],
            [false, false, true, false, false],
            [false, true, false, false, false],
            [true, false, true, false, false],
            [false, true, false, true, false],
        ]
        .iter()
        .map(block_type)
        .collect();
        assert_eq!(types, [1, 2, 3, 2, 2]);
    }
}
