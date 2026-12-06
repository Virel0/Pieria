//! The weights: which input feeds which output, and how strongly (`docs/observations/downmix.md`).

use pieria_core::Error;
use pieria_headers::dts_uhd::channel::{C, CS, L, LC, LFE1, LS, LSR, LSS, R, RC, RS, RSR, RSS};

/// What to fold down to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// One channel, the centre.
    Mono,
    /// Left and right.
    Stereo,
    /// Left, right, centre, low-frequency, and the back pair: ffmpeg's six-channel layout.
    Surround51,
    /// Left, right, centre, low-frequency, and the side pair: the 5.1 ffmpeg folds sources AC-3
    /// has no layout for into, for E-AC-3 and AC-3.
    Side51,
    /// The same without the low-frequency channel, for sources without one.
    Side50,
}

impl Layout {
    /// The speakers of the layout's channels, in order.
    pub fn speakers(self) -> &'static [u32] {
        match self {
            Self::Mono => &[C],
            Self::Stereo => &[L, R],
            Self::Surround51 => &[L, R, C, LFE1, LSR, RSR],
            Self::Side51 => &[L, R, C, LFE1, LSS, RSS],
            Self::Side50 => &[L, R, C, LSS, RSS],
        }
    }
}

/// How loud the centre, the surrounds and the low-frequency channel go into the front pair.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    /// The centre's weight in each of left and right.
    pub centre: f64,
    /// A surround's weight in its side.
    pub surround: f64,
    /// The low-frequency channel's, before it is split between the two sides.
    pub lfe: f64,
}

impl Levels {
    /// ffmpeg's defaults: centre and surrounds 3 dB down, the low-frequency channel left out.
    pub const DEFAULT: Self = Self {
        centre: std::f64::consts::FRAC_1_SQRT_2,
        surround: std::f64::consts::FRAC_1_SQRT_2,
        lfe: 0.0,
    };
}

/// A speaker's part in a fold-down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Left,
    Right,
    Centre,
    Lfe,
    /// The pair between the centre and the front left and right.
    InnerLeft,
    InnerRight,
    BackLeft,
    BackRight,
    SideLeft,
    SideRight,
    BackCentre,
}

/// Each input's role; a pair named only as surrounds is the back pair, or the side pair where
/// a rear pair is there too. None for a speaker no fold-down takes.
fn roles(speakers: &[u32]) -> Result<Vec<Role>, Error> {
    let rear = speakers.iter().any(|&s| s == LSR || s == RSR);
    speakers
        .iter()
        .map(|&s| {
            Ok(match s {
                L => Role::Left,
                R => Role::Right,
                C => Role::Centre,
                LFE1 => Role::Lfe,
                LC => Role::InnerLeft,
                RC => Role::InnerRight,
                LSR => Role::BackLeft,
                RSR => Role::BackRight,
                LSS => Role::SideLeft,
                RSS => Role::SideRight,
                LS if rear => Role::SideLeft,
                RS if rear => Role::SideRight,
                LS => Role::BackLeft,
                RS => Role::BackRight,
                CS => Role::BackCentre,
                _ => {
                    return Err(Error::Unsupported {
                        at: 0,
                        what: "a speaker the downmix doesn't place",
                    });
                }
            })
        })
        .collect()
}

/// The speakers ffmpeg assumes for `channels` channels whose speakers aren't known: mono,
/// stereo, 4.0, 5.0, 5.1, 6.1 and 7.1, in WAVE's order; none for three, which ffmpeg takes as
/// 2.1 with a low-frequency channel Pieria can't tell from a centre.
pub(crate) fn assumed(channels: usize) -> Option<&'static [u32]> {
    Some(match channels {
        1 => &[C],
        2 => &[L, R],
        4 => &[L, R, C, CS],
        5 => &[L, R, C, LSR, RSR],
        6 => &[L, R, C, LFE1, LSR, RSR],
        7 => &[L, R, C, LFE1, CS, LSS, RSS],
        8 => &[L, R, C, LFE1, LSR, RSR, LSS, RSS],
        _ => return None,
    })
}

/// The weights, one row of `speakers.len()` per output channel of `to`, scaled down together
/// so that no row adds up past 1 where `normalize` says to.
pub(crate) fn weights(
    speakers: &[u32],
    to: Layout,
    levels: Levels,
    normalize: bool,
) -> Result<Vec<f64>, Error> {
    let roles = roles(speakers)?;
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let back = roles.contains(&Role::BackLeft);
    let side = roles.contains(&Role::SideLeft);
    // The side layouts' surround pair, after the low-frequency channel where they have one.
    let (sl, sr) = if to == Layout::Side51 { (4, 5) } else { (3, 4) };
    let outputs = to.speakers().len();
    let mut w = vec![0.0; outputs * roles.len()];
    for (i, role) in roles.iter().enumerate() {
        // (output, weight) pairs for this input.
        let feeds: &[(usize, f64)] = &match (to, role) {
            (Layout::Mono, Role::Left | Role::Right | Role::InnerLeft | Role::InnerRight) => {
                vec![(0, half)]
            }
            (Layout::Mono, Role::Centre) => vec![(0, 1.0)],
            (Layout::Mono, Role::Lfe) => vec![],
            (Layout::Mono, _) => vec![(0, levels.surround * half)],
            (Layout::Stereo, Role::Left | Role::InnerLeft) => vec![(0, 1.0)],
            (Layout::Stereo, Role::Right | Role::InnerRight) => vec![(1, 1.0)],
            (Layout::Stereo, Role::Centre) => vec![(0, levels.centre), (1, levels.centre)],
            (Layout::Stereo, Role::Lfe) => vec![(0, levels.lfe * half), (1, levels.lfe * half)],
            (Layout::Stereo, Role::BackLeft | Role::SideLeft) => vec![(0, levels.surround)],
            (Layout::Stereo, Role::BackRight | Role::SideRight) => vec![(1, levels.surround)],
            (Layout::Stereo, Role::BackCentre) => {
                vec![(0, levels.surround * half), (1, levels.surround * half)]
            }
            (Layout::Surround51, Role::Left | Role::InnerLeft) => vec![(0, 1.0)],
            (Layout::Surround51, Role::Right | Role::InnerRight) => vec![(1, 1.0)],
            (Layout::Surround51, Role::Centre) => vec![(2, 1.0)],
            (Layout::Surround51, Role::Lfe) => vec![(3, 1.0)],
            (Layout::Surround51, Role::BackLeft) => vec![(4, 1.0)],
            (Layout::Surround51, Role::BackRight) => vec![(5, 1.0)],
            (Layout::Surround51, Role::SideLeft) => vec![(4, if back { half } else { 1.0 })],
            (Layout::Surround51, Role::SideRight) => vec![(5, if back { half } else { 1.0 })],
            (Layout::Surround51, Role::BackCentre) => vec![(4, half), (5, half)],
            (Layout::Side51 | Layout::Side50, Role::Left | Role::InnerLeft) => vec![(0, 1.0)],
            (Layout::Side51 | Layout::Side50, Role::Right | Role::InnerRight) => vec![(1, 1.0)],
            (Layout::Side51 | Layout::Side50, Role::Centre) => vec![(2, 1.0)],
            (Layout::Side51, Role::Lfe) => vec![(3, 1.0)],
            (Layout::Side50, Role::Lfe) => vec![],
            (Layout::Side51 | Layout::Side50, Role::SideLeft) => vec![(sl, 1.0)],
            (Layout::Side51 | Layout::Side50, Role::SideRight) => vec![(sr, 1.0)],
            (Layout::Side51 | Layout::Side50, Role::BackLeft) => {
                vec![(sl, if side { half } else { 1.0 })]
            }
            (Layout::Side51 | Layout::Side50, Role::BackRight) => {
                vec![(sr, if side { half } else { 1.0 })]
            }
            (Layout::Side51 | Layout::Side50, Role::BackCentre) => vec![(sl, half), (sr, half)],
        };
        for &(o, weight) in feeds {
            if let Some(slot) = w.get_mut(o * roles.len() + i) {
                *slot += weight;
            }
        }
    }
    if normalize {
        let largest = w
            .chunks(roles.len().max(1))
            .map(|row| row.iter().map(|c| c.abs()).sum::<f64>())
            .fold(0.0, f64::max);
        if largest > 1.0 {
            for c in &mut w {
                *c /= largest;
            }
        }
    }
    Ok(w)
}

#[cfg(test)]
mod tests;
