//! Which AC-3 layout a source's channels make, and the sample rate it is encoded at.

use pieria_ac3::Layout;
use pieria_probe::speakers::{self, C, CS, L, LFE1, LS, LSR, LSS, R, RS, RSR, RSS};

/// The layout a source with these speakers (one `pieria_probe::speakers` bit per channel, 0
/// where the stream doesn't say) is encoded as, and for each of the layout's channels, in its
/// order, the source channel that feeds it. Side and rear surrounds both count as surrounds, but
/// a source with both, as 7.1 has, has no AC-3 layout. Without speakers, one channel is mono,
/// two are stereo and six are 5.1 in WAV's order (L, R, C, LFE, Ls, Rs), as ffmpeg takes them.
pub(super) fn of(source: &[u32]) -> Option<(Layout, Vec<usize>)> {
    let named: Vec<u32> = if source.contains(&0) {
        match source.len() {
            1 => vec![C],
            2 => vec![L, R],
            6 => vec![L, R, C, LFE1, LS, RS],
            _ => return None,
        }
    } else {
        source.iter().map(|&s| surround(s)).collect::<Option<_>>()?
    };
    let all = named.iter().fold(0, |m, &s| m | s);
    if all.count_ones() as usize != named.len() {
        return None;
    }
    let layout = (1..=7)
        .flat_map(|acmod| [false, true].map(|lfe| Layout { acmod, lfe }))
        .find(|l| l.locations().fold(0, |m, loc| m | speakers::from_ac3(loc)) == all)?;
    let order = layout
        .locations()
        .map(|loc| named.iter().position(|&s| s == speakers::from_ac3(loc)))
        .collect::<Option<_>>()?;
    Some((layout, order))
}

/// A speaker as the layouts name it: a side or rear surround as a plain one. Anything else
/// AC-3 has no place for gives `None`.
fn surround(speaker: u32) -> Option<u32> {
    match speaker {
        LSS | LSR => Some(LS),
        RSS | RSR => Some(RS),
        L | R | C | LS | RS | CS | LFE1 => Some(speaker),
        _ => None,
    }
}

/// The sample rate a source at `rate` is encoded at: its own if the format has it, else the
/// lowest of 32, 44.1 and 48 kHz above it, or 48 kHz, as ffmpeg picks.
pub(super) fn rate_for(rate: u32) -> u32 {
    [32_000, 44_100, 48_000]
        .into_iter()
        .find(|&r| r >= rate)
        .unwrap_or(48_000)
}

#[cfg(test)]
mod tests;
