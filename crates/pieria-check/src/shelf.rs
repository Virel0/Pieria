//! Where a track's sound stops: a lossy encoder that saves bits drops everything above some
//! frequency, and the drop is as steep as its filter, unlike how music, speech and old recordings
//! fade out towards the top. A track made from such a source keeps the drop, whatever it is stored
//! as since. `docs/decisions/check-source.md` says what the numbers rest on.

use crate::spectrum::Transform;

/// The transform's size: 12 Hz to a bin at 48 kHz.
const POINTS: usize = 4096;

/// The width of the bands the power is summed into, in Hz.
const BAND: usize = 100;

/// Where an edge is looked for, in Hz: below it dull recordings end, above it ordinary resampling
/// and the filters of converters do.
const LOWEST: usize = 14_000;
const HIGHEST: usize = 19_900;

/// How much less, in dB, there is on one side of an edge than on the other, and within how many
/// bands.
const DROP: f64 = 25.0;
const STEEP: usize = 5;

/// How many bands on the near side of an edge are averaged.
const NEAR: usize = 5;

/// A band that holds more than this many dB below full scale has sound in it, rather than the
/// noise of 16-bit rounding, which is at about −122 in a band of 100 Hz.
const SOUND: f64 = -108.0;

/// A stretch is judged if the kilohertz below [`LOWEST`] holds this much in each band on average.
const LIVELY: f64 = -95.0;

/// The seconds a stretch takes.
const STRETCH: usize = 2;

/// What a stretch shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Top {
    /// The sound stops at this frequency, in Hz.
    Edge(u32),
    /// There's nearly as much sound up to [`HIGHEST`].
    Open,
    /// It fades out on the way, as quiet and dull sound does.
    Fades,
    /// Too little sound near the top to judge.
    Dull,
}

/// What each stretch of a passage of planar `channels` at `rate` shows; none for a rate that can't
/// hold the frequencies in question.
pub(crate) fn tops(channels: &[&[f32]], rate: u32) -> Vec<Top> {
    let rate = rate as usize;
    if rate < 44_100 || channels.is_empty() {
        return Vec::new();
    }
    let transform = Transform::new(POINTS);
    let window: Vec<f32> = (0..POINTS)
        .map(|i| {
            let x = std::f64::consts::TAU * i as f64 / POINTS as f64;
            // Blackman's: its far sidelobes lie low enough not to fill the band above an edge.
            (0.42 - 0.5 * x.cos() + 0.08 * (2.0 * x).cos()) as f32
        })
        .collect();
    // What a full-scale sine's bins sum to.
    let scale: f64 = window.iter().map(|&w| f64::from(w).powi(2)).sum::<f64>();
    let scale = scale * POINTS as f64 / 4.0;
    let len = channels.iter().map(|c| c.len()).min().unwrap_or(0);
    let stretch = rate * STRETCH;
    (0..len / stretch)
        .map(|s| {
            let mut power = vec![0.0; POINTS / 2 + 1];
            for pair in channels.chunks(2) {
                for at in (s * stretch..(s + 1) * stretch).step_by(POINTS / 2) {
                    let end = (at + POINTS).min(len);
                    let pair = [pair.first(), pair.get(1)]
                        .map(|c| c.and_then(|c| c.get(at..end)).unwrap_or_default());
                    transform.add_power(pair, &window, &mut power);
                }
            }
            let frames = stretch.div_ceil(POINTS / 2);
            top(&bands(&power, rate, scale * frames as f64))
        })
        .collect()
}

/// The power in each band of [`BAND`] Hz, in dB below full scale.
fn bands(power: &[f64], rate: usize, scale: f64) -> Vec<f64> {
    let mut sums = vec![0.0; rate / 2 / BAND];
    for (k, p) in power.iter().enumerate() {
        if let Some(sum) = sums.get_mut(k * rate / POINTS / BAND) {
            *sum += p;
        }
    }
    sums.iter()
        .map(|s| 10.0 * (s / scale).max(1e-20).log10())
        .collect()
}

/// What a stretch with these bands shows.
fn top(bands: &[f64]) -> Top {
    let mean = |from: usize, to: usize| {
        let part = bands.get(from..to).unwrap_or_default();
        part.iter().sum::<f64>() / part.len().max(1) as f64
    };
    let (low, high) = (LOWEST / BAND, HIGHEST / BAND);
    if mean(low - 10, low) < LIVELY {
        return Top::Dull;
    }
    // The steepest place whose far side stays down all the way to the top.
    let mut best: Option<(f64, usize)> = None;
    for at in low..=high {
        let above = bands.get(at + STEEP..).unwrap_or_default();
        let loudest = above.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let drop = mean(at - NEAR, at) - loudest;
        if drop >= DROP && best.is_none_or(|(most, _)| drop > most) {
            best = Some((drop, at));
        }
    }
    if let Some((_, at)) = best {
        // Where within the steep part the level has fallen half way.
        let near = mean(at - NEAR, at);
        let fallen = |b: usize| bands.get(b).is_some_and(|&v| v < near - DROP / 2.0);
        let edge = (at..at + STEEP).find(|&b| fallen(b)).unwrap_or(at + STEEP);
        if edge <= high {
            return Top::Edge(u32::try_from(edge * BAND).unwrap_or(0));
        }
    }
    // Clipping makes a little sound at every frequency, which isn't the recording's.
    let least = SOUND.max(mean(low - 10, low) - DROP);
    let open = bands
        .get(low..=high)
        .is_some_and(|b| b.iter().all(|&v| v > least));
    if open { Top::Open } else { Top::Fades }
}

/// Whether a track's stretches, passage by passage, show one edge: where it is, `Some(None)` if
/// there's sound above any, and `None` if they don't tell.
pub(crate) fn judge(passages: &[Vec<Top>]) -> Option<Option<u32>> {
    let all: Vec<Top> = passages.iter().flatten().copied().collect();
    let open = all.iter().filter(|t| **t == Top::Open).count();
    let judged = all.iter().filter(|t| **t != Top::Dull).count();
    if open >= 3 || (open > 0 && open * 3 >= judged) {
        return Some(None);
    }
    let mut edges: Vec<u32> = all
        .iter()
        .filter_map(|t| match t {
            Top::Edge(hz) => Some(*hz),
            _ => None,
        })
        .collect();
    edges.sort_unstable();
    let middle = *edges.get(edges.len() / 2)?;
    let same = |t: &Top| matches!(t, Top::Edge(hz) if hz.abs_diff(middle) <= 300);
    let alike = all.iter().filter(|t| same(t)).count();
    let places = passages.iter().filter(|p| p.iter().any(same)).count();
    (open == 0 && alike >= 3 && places >= 2 && alike * 3 >= judged * 2).then_some(Some(middle))
}

#[cfg(test)]
mod tests;
