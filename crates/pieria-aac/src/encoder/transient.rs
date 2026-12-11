//! Finding attacks, where short windows keep the quantization noise from spreading back before a
//! sudden rise (pre-echo), and grouping a short frame's windows. As in `pieria-mp3`'s encoder,
//! the signal's first difference stresses its high frequencies, where attacks show and steady low
//! notes don't; an attack is a run of 128 samples (a short window's step) with ten times the
//! energy of the most in the four runs before it. A frame's runs are the eight its short windows
//! step through, from sample 448 of its 2048 to 1600.

use super::mdct::{LONG, SHORT, SHORT_START, SHORT_STEP, START, STOP};

/// Samples in a run.
const RUN: usize = SHORT_STEP;
/// How many times the energy of the runs before a run must have to be an attack.
const RISE: f32 = 10.0;
/// Runs quieter than this aren't attacks: about -70 dB below full scale per sample.
const FLOOR: f32 = RUN as f32 * 1e-7;
/// The runs before a run that it is compared with.
const BEFORE_RUNS: usize = 4;

/// Samples before a frame's span that [`runs`] reads.
pub(crate) const BEFORE: usize = BEFORE_RUNS * RUN + 1 - SHORT_START;

/// The energy of the first difference in each of the frame's eight runs and the four before
/// them, from `pcm`, which holds [`BEFORE`] samples before the span at `pcm[at]` and the span.
fn energies(pcm: &[f32], at: usize) -> [f32; 12] {
    let mut out = [0.0f32; 12];
    let Some(first) = (at + SHORT_START).checked_sub(BEFORE_RUNS * RUN + 1) else {
        return out;
    };
    for (i, e) in out.iter_mut().enumerate() {
        let from = first + i * RUN;
        let run = pcm.get(from..from + RUN + 1).unwrap_or_default();
        *e = run
            .windows(2)
            .map(|w| match w {
                [a, b] => (b - a) * (b - a),
                _ => 0.0,
            })
            .sum();
    }
    out
}

/// Which of the frame's eight runs are attacks, as a bit each (run j at bit j), for the span at
/// `pcm[at]`.
pub(crate) fn attacks(pcm: &[f32], at: usize) -> u8 {
    let e = energies(pcm, at);
    let mut flags = 0u8;
    for (j, w) in e.windows(BEFORE_RUNS + 1).enumerate() {
        let (before, now) = w.split_at(BEFORE_RUNS);
        let now = now.first().copied().unwrap_or(0.0);
        let most = before.iter().copied().fold(0.0f32, f32::max);
        if now > FLOOR && now > RISE * most {
            flags |= 1 << j;
        }
    }
    flags
}

/// Whether frame g of `wanted` (frames g - 2 to g + 2, those with attacks) is short: it has an
/// attack, or lies between two that have.
fn short(wanted: &[bool; 5], g: usize) -> bool {
    let at = |i: usize| wanted.get(i).copied().unwrap_or(false);
    at(g) || (at(g - 1) && at(g + 1))
}

/// Frame g's window sequence from whether frames g - 2 to g + 2 have attacks: eight short where
/// it has one or lies between two; start before a short frame, stop after one, long otherwise.
pub(crate) fn sequence(wanted: &[bool; 5]) -> u8 {
    match (short(wanted, 1), short(wanted, 2), short(wanted, 3)) {
        (_, true, _) => SHORT,
        (false, false, true) => START,
        (true, false, false) => STOP,
        _ => LONG,
    }
}

/// A short frame's groups from its runs' attacks (in any channel): a group starts at the first
/// window, at each attack and at the window after one; gives each group's window count and how
/// many groups.
pub(crate) fn groups(attacks: u8) -> ([u8; 8], usize) {
    let mut sizes = [0u8; 8];
    let mut count = 0usize;
    for j in 0..8 {
        let starts = j == 0 || attacks >> j & 1 == 1 || attacks >> (j - 1) & 1 == 1;
        if starts {
            count += 1;
        }
        if let Some(s) = sizes.get_mut(count - 1) {
            *s += 1;
        }
    }
    (sizes, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_after_quiet_is_an_attack_and_a_steady_tone_isnt() {
        let tone: Vec<f32> = (0..6000).map(|n| 0.5 * (n as f32 * 0.05).sin()).collect();
        assert_eq!(attacks(&tone, 1000), 0);
        let mut click = vec![0.001f32; 6000];
        click[1000 + 448 + 3 * 128 + 50] = 0.8;
        assert_eq!(attacks(&click, 1000), 1 << 3);
        // Outside the frame's runs.
        assert_eq!(attacks(&click, 2000), 0);
        // Too short of history: none.
        assert_eq!(attacks(&click, 10), 0);
    }

    #[test]
    fn sequences_frame_short_frames_with_start_and_stop() {
        let sequences: Vec<u8> = [
            [false, false, false, true, false],
            [false, false, true, false, false],
            [false, true, false, false, false],
            [true, false, true, false, false],
            [false, true, false, true, false],
        ]
        .iter()
        .map(sequence)
        .collect();
        assert_eq!(sequences, [START, SHORT, STOP, SHORT, SHORT]);
    }

    #[test]
    fn groups_split_at_attacks() {
        assert_eq!(groups(0), ([8, 0, 0, 0, 0, 0, 0, 0], 1));
        assert_eq!(groups(1 << 3), ([3, 1, 4, 0, 0, 0, 0, 0], 3));
        assert_eq!(groups(1), ([1, 7, 0, 0, 0, 0, 0, 0], 2));
        assert_eq!(groups(1 << 7), ([7, 1, 0, 0, 0, 0, 0, 0], 2));
    }
}
