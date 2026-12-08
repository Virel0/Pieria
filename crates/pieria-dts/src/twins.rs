//! The code compiled for wider instructions beside its twin, for the `dts_twins` fuzz target and
//! the tests to compare (see `docs/decisions/simd.md`). Not part of the crate's interface.

use crate::filter::{BANDS, Modulation, Synthesis};

/// What the synthesis filter bank makes of `slots`, each 32 subband samples, after `before`
/// (run through it first, its output dropped), with the perfect reconstruction filter if
/// `perfect`: by the code for wider instructions where this processor has it, and by the twin.
pub fn synthesis(
    before: &[[f32; BANDS]],
    slots: &[[f32; BANDS]],
    perfect: bool,
) -> (Option<Vec<f32>>, Vec<f32>) {
    let m = Modulation::default();
    let run = |wide: bool| {
        let mut bank = Synthesis::default();
        let mut out = vec![0.0; BANDS * before.len().max(slots.len())];
        for (part, len) in [(before, before.len()), (slots, slots.len())] {
            let out = out.get_mut(..BANDS * len).unwrap_or_default();
            if wide {
                crate::simd::synthesis(&mut bank, &m, perfect, part, 1.0, out);
            } else {
                bank.run_scalar(&m, perfect, part, 1.0, out);
            }
        }
        out.truncate(BANDS * slots.len());
        out
    };
    (crate::simd::wide().then(|| run(true)), run(false))
}
