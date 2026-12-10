//! Which of AAC's channel configurations a source's channels make, and the sample rate it is
//! encoded at.

use pieria_probe::speakers::{C, L, LFE1, LS, LSR, LSS, R, RS, RSR, RSS};

/// The configurations the encoder writes, by their speakers in the order the frames code them:
/// mono, stereo, 3.0, 5.0 and 5.1.
const CONFIGURATIONS: [&[u32]; 5] = [
    &[C],
    &[L, R],
    &[C, L, R],
    &[C, L, R, LS, RS],
    &[C, L, R, LS, RS, LFE1],
];

/// For each channel of the configuration a source with these speakers (one
/// `pieria_probe::speakers` bit per channel, 0 where the stream doesn't say) is encoded as, in the
/// order the frames code them, the source channel that feeds it. Side and rear surrounds both
/// count as surrounds; any one speaker alone is mono. Without speakers, one channel is mono, two
/// are stereo, five 5.0 and six 5.1 in WAV's order (L, R, C, then the LFE, then Ls and Rs), as
/// ffmpeg takes them.
pub(super) fn of(source: &[u32]) -> Option<Vec<usize>> {
    if source.len() == 1 {
        return Some(vec![0]);
    }
    let named: Vec<u32> = if source.contains(&0) {
        match source.len() {
            2 => vec![L, R],
            5 => vec![L, R, C, LS, RS],
            6 => vec![L, R, C, LFE1, LS, RS],
            _ => return None,
        }
    } else {
        source.iter().map(|&s| surround(s)).collect()
    };
    let all = named.iter().fold(0, |m, &s| m | s);
    if all.count_ones() as usize != named.len() {
        return None;
    }
    let configuration = CONFIGURATIONS
        .iter()
        .find(|c| c.iter().fold(0, |m, &s| m | s) == all)?;
    configuration
        .iter()
        .map(|&s| named.iter().position(|&n| n == s))
        .collect()
}

/// A speaker as the configurations name it: a side or rear surround as a plain one.
fn surround(speaker: u32) -> u32 {
    match speaker {
        LSS | LSR => LS,
        RSS | RSR => RS,
        _ => speaker,
    }
}

/// AAC's sample rates.
const RATES: [u32; 13] = [
    7350, 8000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 64_000, 88_200,
    96_000,
];

/// The rate a source at `rate` is encoded at: the nearest AAC has (the lower of two as near), as
/// ffmpeg picks for its AAC encoder (`docs/observations/aac-encoding.md`).
pub(super) fn rate_for(rate: u32) -> u32 {
    RATES
        .iter()
        .copied()
        .min_by_key(|&r| (r.abs_diff(rate), r))
        .unwrap_or(48_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_speakers_in_the_coded_order() {
        // WAV's 5.1 with side surrounds: L R C LFE Ls Rs.
        assert_eq!(of(&[L, R, C, LFE1, LSS, RSS]).unwrap(), [2, 0, 1, 4, 5, 3]);
        assert_eq!(of(&[L, R, C, LSR, RSR]).unwrap(), [2, 0, 1, 3, 4]);
        assert_eq!(of(&[R, L]).unwrap(), [1, 0]);
        assert_eq!(of(&[C, L, R]).unwrap(), [0, 1, 2]);
        assert_eq!(of(&[L]).unwrap(), [0]);
        assert_eq!(of(&[0; 6]).unwrap(), [2, 0, 1, 4, 5, 3]);
        assert_eq!(of(&[0; 2]).unwrap(), [0, 1]);
        // 2.1, quad, 7.1 and three unknown channels have no configuration here.
        assert!(of(&[L, R, LFE1]).is_none());
        assert!(of(&[L, R, LSR, RSR]).is_none());
        assert!(of(&[L, R, C, LFE1, LSR, RSR, LSS, RSS]).is_none());
        assert!(of(&[0; 3]).is_none());
        // Two speakers the same.
        assert!(of(&[LSS, LSR, C, L, R]).is_none());
    }

    #[test]
    fn rates_go_to_the_nearest_aac_has() {
        assert_eq!(rate_for(44_100), 44_100);
        assert_eq!(rate_for(192_000), 96_000);
        assert_eq!(rate_for(176_400), 96_000);
        assert_eq!(rate_for(50_000), 48_000);
        assert_eq!(rate_for(6000), 7350);
        assert_eq!(rate_for(37_800), 32_000);
    }
}
