//! A frame's envelopes for the adjustment, and the sinusoid flags each holds.

use super::super::grid::Borders;
use super::super::levels::Levels;
use super::super::{Channel, Envelope, MAX_BANDS, MAX_ENVELOPES};

/// The frame's sinusoid flags before and from its transient: a band flagged now starts at the
/// transient unless the last frame's last envelope held it too. Keeps what this frame's last
/// envelope holds in `last`.
pub(super) fn sinusoids(
    last: &mut [bool; MAX_BANDS],
    channel: &Channel,
    borders: &Borders,
) -> [[bool; MAX_BANDS]; 2] {
    let now = if channel.has_sinusoids {
        channel.sinusoids
    } else {
        [false; MAX_BANDS]
    };
    let mut kept = now;
    for (k, &before) in kept.iter_mut().zip(last.iter()) {
        *k &= before;
    }
    let first = borders.transient.unwrap_or(0);
    *last = if first < channel.grid.envelopes {
        now
    } else {
        kept
    };
    [kept, now]
}

/// Builds the frame's envelopes and hands them to `run`.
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
