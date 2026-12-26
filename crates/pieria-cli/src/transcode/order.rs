//! The decoding times of pictures coded in another order than they are shown in, as the
//! processor's encoder codes B pictures. They hang on a segment's own pictures alone, each segment
//! starting with an IDR picture, so that a run from a later segment gives the times a full run does.

use super::hls::Picture;

/// Added to how long a decoder holds pictures back: what times rounded to a millisecond, as
/// Matroska's are, may be out by between them.
const ROUNDED_NS: i64 = 1_000_000;

/// When `pictures` are shown, in rising order: the times to decode them at where a picture may be
/// shown before it is decoded, as an edit list makes up for.
pub(crate) fn shown(pictures: &[Picture]) -> Vec<i64> {
    let mut shown: Vec<i64> = pictures.iter().map(|p| p.ns).collect();
    shown.sort_unstable();
    shown
}

/// How much sooner than the pictures are shown they are decoded in turn, where a decoder holds back
/// `reordered` of them, which last `frame_ns` each unless they come unevenly.
pub(crate) fn delay(reordered: usize, frame_ns: i64) -> i64 {
    match i64::try_from(reordered) {
        Ok(0) => 0,
        held => (held.unwrap_or(i64::MAX).saturating_mul(frame_ns)).saturating_add(ROUNDED_NS),
    }
}

/// When to decode `pictures` where none may be shown before it is decoded: at the times they are
/// shown, in rising order, less `delay`. That is late enough for a picture where the ones shown
/// after it, but coded before, come more than `delay` apart; they then share the time there is
/// until it is shown. The segment after starts `delay` before it is shown, later than all of these.
pub(crate) fn decoded(pictures: &[Picture], delay: i64) -> Vec<i64> {
    // By when each has to be decoded: before it and any after it are shown.
    let mut by: Vec<i64> = pictures.iter().map(|p| p.ns).collect();
    let mut soonest = i64::MAX;
    for ns in by.iter_mut().rev() {
        soonest = soonest.min(*ns);
        *ns = soonest;
    }
    let mut out: Vec<i64> = Vec::with_capacity(by.len());
    let mut shown = shown(pictures).into_iter();
    for same in by.chunk_by(|a, b| a == b) {
        // How many are still to be decoded by then, this one among them.
        let left = (1..=same.len() as i64).rev();
        for (left, (&by, ns)) in left.zip(same.iter().zip(&mut shown)) {
            let shared = out.last().map_or(by, |&last| last + (by - last) / left);
            out.push(shared.min(ns.saturating_sub(delay)));
        }
    }
    out
}

#[cfg(test)]
mod tests;
