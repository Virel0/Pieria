//! The passes of a hybrid block decoded with its correction
//! (`docs/observations/wavpack-hybrid.md`).

use super::{Pass, apply, run, update_clipped};

/// [`super::run`] for a hybrid block with its correction: `rests` holds what each lossy sample
/// lacks of its lossless one, interleaved as `out`, and comes out holding it after the passes.
/// Only terms -1 and -2 change it: they predict a channel from the other's sample of the same
/// frame, and take that sample's lossless value for it, while the weights move by the lossy
/// samples and the samples after are predicted from the lossy ones. The other passes run as
/// [`super::run`] runs them, on the lossy samples alone.
pub(crate) fn run_corrected(out: &mut [i32], rests: &mut [i32], passes: &[Pass], stereo: bool) {
    if !stereo {
        return run(out, passes, false);
    }
    let mut rest = passes;
    while !rest.is_empty() {
        let plain = rest
            .iter()
            .take_while(|p| !matches!(p.term, -1 | -2))
            .count();
        let (group, after) = rest.split_at_checked(plain).unwrap_or((rest, &[]));
        run(out, group, true);
        let Some((pass, after)) = after.split_first() else {
            return;
        };
        cross_corrected(out, rests, pass);
        rest = after;
    }
}

/// [`super::cross`] for terms -1 and -2 with the rests of [`run_corrected`].
fn cross_corrected(pairs: &mut [i32], rests: &mut [i32], pass: &Pass) {
    let delta = pass.delta;
    let [mut weight_a, mut weight_b] = pass.weight;
    let mut sample_a = pass.samples.first().map_or(0, |s| s[0]);
    let mut sample_b = pass.samples.get(1).map_or(0, |s| s[0]);
    let (pairs, _) = pairs.as_chunks_mut::<2>();
    let (rests, _) = rests.as_chunks_mut::<2>();
    for ([a, b], [rest_a, rest_b]) in pairs.iter_mut().zip(rests.iter_mut()) {
        let (ra, rb) = (*a, *b);
        if pass.term == -1 {
            let out_a = ra.wrapping_add(apply(weight_a, sample_a));
            weight_a = update_clipped(weight_a, delta, sample_a, ra);
            let exact_a = out_a.wrapping_add(*rest_a);
            let out_b = rb.wrapping_add(apply(weight_b, out_a));
            let exact_b = rb
                .wrapping_add(*rest_b)
                .wrapping_add(apply(weight_b, exact_a));
            weight_b = update_clipped(weight_b, delta, out_a, rb);
            *rest_b = exact_b.wrapping_sub(out_b);
            (*a, *b) = (out_a, out_b);
            sample_a = out_b;
        } else {
            let out_b = rb.wrapping_add(apply(weight_b, sample_b));
            weight_b = update_clipped(weight_b, delta, sample_b, rb);
            let exact_b = out_b.wrapping_add(*rest_b);
            let out_a = ra.wrapping_add(apply(weight_a, out_b));
            let exact_a = ra
                .wrapping_add(*rest_a)
                .wrapping_add(apply(weight_a, exact_b));
            weight_a = update_clipped(weight_a, delta, out_b, ra);
            *rest_a = exact_a.wrapping_sub(out_a);
            (*a, *b) = (out_a, out_b);
            sample_b = out_a;
        }
    }
}
