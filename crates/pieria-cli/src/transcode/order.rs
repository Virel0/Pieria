//! The decoding times of pictures coded in another order than they are shown in, as the
//! processor's encoder codes B pictures. A stream's pictures are decoded at its presentation
//! times in rising order, one after another: those of a segment on its own, as each starts with
//! an IDR picture, so that a run from a later segment gives the times a full run does.

use super::hls::Picture;

/// The longest a picture's decoding is put before the segment's first picture is shown, for each
/// picture held back: MPEG-TS's times start 1.4 s after zero, and two of these fit in it.
const LONGEST_NS: i64 = 500_000_000;

/// How long a picture that is alone in its segment is taken to last.
const ALONE_NS: i64 = 40_000_000;

/// When `pictures` are shown, in rising order: the times to decode them at where a picture may be
/// shown before it is decoded, as fMP4's signed offsets allow.
pub(crate) fn shown(pictures: &[Picture]) -> Vec<i64> {
    let mut shown: Vec<i64> = pictures.iter().map(|p| p.ns).collect();
    shown.sort_unstable();
    shown
}

/// When to decode `pictures` where none may be shown before it is decoded, a decoder holding back
/// `reordered` at most: each as many pictures sooner, the first ones at the interval the segment
/// starts with. Where pictures come unevenly that could be no later than the last picture
/// `before` them was decoded; they then share what time there is.
pub(crate) fn ahead(pictures: &[Picture], reordered: usize, before: Option<i64>) -> Vec<i64> {
    let shown = shown(pictures);
    let Some(&first) = shown.first().filter(|_| reordered > 0) else {
        return pictures.iter().map(|p| p.ns).collect();
    };
    let steps = shown.windows(2).take(reordered);
    let steps = steps.filter_map(|w| Some(w.last()? - w.first()?));
    let mut step = steps.min().unwrap_or(ALONE_NS).min(LONGEST_NS);
    let held = i64::try_from(reordered).unwrap_or(i64::MAX);
    if let Some(room) = before.map(|b| first.saturating_sub(b)) {
        step = step.min(room / held.saturating_add(1));
    }
    let sooner = (1..=held).rev().map(|n| first.saturating_sub(n * step));
    sooner.chain(shown).take(pictures.len()).collect()
}

#[cfg(test)]
mod tests;
