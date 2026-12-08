//! A frame's envelopes for the adjustment, and the sinusoid flags each holds.

use super::super::grid::Borders;
use super::super::levels::Levels;
use super::super::qmf::SUBBANDS;
use super::super::{Channel, Envelope, MAX_BANDS, MAX_ENVELOPES};

/// The frame's sinusoid flags before and from its transient: a band flagged now starts at the
/// transient unless the last frame's last envelope held a sinusoid in the subband this band
/// places its own in, its middle one, counting subbands from each frame's range's first
/// (`docs/observations/aac-sbr-decode.md`). Keeps the subbands this frame's last envelope
/// holds sinusoids in, in `last`; `high` is the high-resolution bands' edges.
#[inline(always)]
pub(super) fn sinusoids(
    last: &mut [bool; SUBBANDS],
    high: &[u8],
    channel: &Channel,
    borders: &Borders,
) -> [[bool; MAX_BANDS]; 2] {
    let now = if channel.has_sinusoids {
        channel.sinusoids
    } else {
        [false; MAX_BANDS]
    };
    let first = usize::from(high.first().copied().unwrap_or_default());
    // Each band's sinusoid subband, counted from the range's first.
    let middle = |b: usize| match (high.get(b), high.get(b + 1)) {
        (Some(&lo), Some(&hi)) => Some((usize::from(lo) + usize::from(hi)) / 2 - first),
        _ => None,
    };
    let mut kept = now;
    for (b, k) in kept.iter_mut().enumerate() {
        *k &= middle(b).is_some_and(|m| last.get(m).copied().unwrap_or(false));
    }
    let transient = borders.transient.unwrap_or(0);
    let held = if transient < channel.grid.envelopes {
        now
    } else {
        kept
    };
    *last = [false; SUBBANDS];
    for (b, _) in held.iter().enumerate().filter(|(_, h)| **h) {
        if let Some(x) = middle(b).and_then(|m| last.get_mut(m)) {
            *x = true;
        }
    }
    [kept, now]
}

/// Builds the frame's envelopes and hands them to `run`.
#[inline(always)]
pub(super) fn envelopes(
    transient_first: bool,
    borders: &Borders,
    channel: &Channel,
    levels: &Levels,
    sinusoids: &[[bool; MAX_BANDS]; 2],
    run: impl FnOnce(&[Envelope<'_>]),
) {
    let n = channel.grid.envelopes.min(MAX_ENVELOPES);
    let noise = borders.noise();
    let [kept, now] = sinusoids;
    // A newly flagged sinusoid starts at the frame's transient, if it has one.
    let first = borders.transient.unwrap_or(0);
    let mut list: [Envelope<'_>; MAX_ENVELOPES] = std::array::from_fn(|_| Envelope::default());
    for (e, slot) in list.iter_mut().enumerate().take(n) {
        let (Some(&from), Some(&to)) = (borders.envelopes().get(e), borders.envelopes().get(e + 1))
        else {
            continue;
        };
        let q = usize::from(noise.len() > 2 && noise.get(1).is_some_and(|&m| from >= m));
        let transient = borders.transient == Some(e) || (e == 0 && transient_first);
        *slot = Envelope {
            slots: from..to,
            high_resolution: channel
                .grid
                .high_resolution
                .get(e)
                .copied()
                .unwrap_or(false),
            energies: levels.energies.get(e).map_or(&[][..], |v| &v[..]),
            noise: levels.ratios.get(q).map_or(&[][..], |v| &v[..]),
            sinusoids: if e >= first { &now[..] } else { &kept[..] },
            transient,
        };
    }
    run(list.get(..n).unwrap_or_default());
}
