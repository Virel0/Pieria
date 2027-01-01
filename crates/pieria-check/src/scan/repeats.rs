//! Look for a loop of a short decoded passage, at common frame lengths.
//! Compare whole groups and tolerate an unaligned first group. Never hash audio.
use std::collections::VecDeque;

const GROUP: usize = 64;
const LAGS: [usize; 7] = [256, 512, 960, 1024, 1152, 1536, 2048];
const HISTORY: usize = 2048 / GROUP;

struct Group {
    samples: [f32; GROUP],
    energy: f64,
}

impl Group {
    fn new(samples: [f32; GROUP]) -> Self {
        let energy = samples.iter().map(|&s| f64::from(s).powi(2)).sum();
        Self { samples, energy }
    }
}

// Lossy coding can perturb even a perfect loop. Compare squared error
// with the mean energy of both groups. Check every group, then require
// a tighter fit across three full lags. Exact matches retain their
// shorter threshold even when a weak near-match preceded them.
#[derive(Clone, Copy, Default)]
struct Run {
    exact: usize,
    close: usize,
    error: f64,
    energy: f64,
}

impl Run {
    fn compare(&mut self, left: &Group, right: &Group) {
        self.exact = if left.samples == right.samples {
            self.exact.saturating_add(GROUP)
        } else {
            0
        };
        // Cache group energy once across all lags. Most unrelated blocks
        // exceed the error budget within a few samples.
        let energy = (left.energy + right.energy) * 0.5;
        let mut error = 0.;
        if self.exact == 0 {
            for (&a, &b) in left.samples.iter().zip(&right.samples) {
                error += (f64::from(a) - f64::from(b)).powi(2);
                if error > energy * 0.15 {
                    break;
                }
            }
        }
        if error > energy * 0.15 || energy < 0.0001 {
            self.close = 0;
            self.energy = 0.;
            self.error = 0.;
            return;
        }
        self.close = self.close.saturating_add(GROUP);
        self.error += error;
        self.energy += energy;
    }
}

/// Recent groups and the length of the current match at each distance.
pub(super) struct Repeats {
    history: VecDeque<Group>,
    group: [f32; GROUP],
    used: usize,
    matches: [Run; LAGS.len()],
    notified: bool,
}

impl Default for Repeats {
    fn default() -> Self {
        Self {
            history: VecDeque::with_capacity(HISTORY),
            group: [0.; GROUP],
            used: 0,
            matches: [Run::default(); LAGS.len()],
            notified: false,
        }
    }
}

impl Repeats {
    /// Return the first sample of the evidence when a new repetition is found.
    pub(super) fn push(&mut self, sample: f32, at: u64) -> Option<u64> {
        *self.group.get_mut(self.used)? = sample;
        self.used += 1;
        if self.used < GROUP {
            return None;
        }
        self.used = 0;
        let current = Group::new(self.group);
        let mut found = None;
        let mut continuing = false;
        for (lag, count) in LAGS.into_iter().zip(&mut self.matches) {
            let groups = lag / GROUP;
            let previous = self
                .history
                .len()
                .checked_sub(groups)
                .and_then(|n| self.history.get(n));
            let Some(previous) = previous else {
                continue;
            };
            count.compare(previous, &current);
            let exact = 2 * lag - GROUP;
            let close = 3 * lag;
            continuing |= count.exact >= exact || count.close >= close;
            if self.notified {
                continue;
            }
            let span = if count.exact == exact {
                exact
            } else if count.close == close {
                if count.error > 0.03 * count.energy {
                    // A loop can start roughly and settle. Measure the next three lags afresh.
                    *count = Run {
                        exact: count.exact,
                        ..Run::default()
                    };
                    continue;
                }
                close
            } else {
                continue;
            };
            if varied(
                self.history
                    .iter()
                    .rev()
                    .take(groups)
                    .rev()
                    .flat_map(|group| &group.samples)
                    .copied(),
                span == exact,
            ) {
                self.notified = true;
                found = Some((at + 1).saturating_sub((lag + span) as u64));
            }
        }
        if !continuing {
            self.notified = false;
        }
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(current);
        found
    }
}

// Exclude quiet material, DC and simple tones. For a sine, the sum of the
// neighbours is a constant times the middle sample. Fit that factor over
// the period and require a residual above the quantization floor.
fn varied(mut samples: impl Iterator<Item = f32> + Clone, exact: bool) -> bool {
    let original = samples.clone();
    let (Some(first), Some(second)) = (samples.next(), samples.next()) else {
        return false;
    };
    let (mut a, mut b) = (f64::from(first), f64::from(second));
    let (mut power, mut cross, mut sides, mut peak) = (0., 0., 0., 0_f64);
    for c in samples.map(f64::from) {
        power += b * b;
        cross += b * (a + c);
        sides += (a + c) * (a + c);
        peak = peak.max(b.abs());
        a = b;
        b = c;
    }
    if peak < 0.02 || power <= 0. {
        return false;
    }
    let residual = sides - cross * cross / power;
    if residual > power * 0.002 {
        return !tone_pair(original);
    }
    // A short pure tone with a broken seam has its residual concentrated
    // at the join. Retain that exact-loop case, but suppress stable overtone
    // pairs whose small residual is spread throughout each period.
    if !exact || residual <= power * 1e-5 {
        return false;
    }
    let mut prev = (f64::from(first), f64::from(second));
    for c in original.skip(2).map(f64::from) {
        let difference = prev.0 + c - (cross / power) * prev.1;
        if difference * difference > residual * 0.125 {
            return true;
        }
        prev = (prev.1, c);
    }
    false
}

// For a pair of stationary tones, x[n-2] + x[n+2] is a linear
// combination of x[n] and x[n-1] + x[n+1]. Fit both coefficients
// only on a candidate loop. The near-singular single-tone case was
// already excluded. A recording with two sustained notes can repeat
// perfectly even after compression.
fn tone_pair(samples: impl Iterator<Item = f32>) -> bool {
    let mut values = samples.map(f64::from);
    let (Some(mut a), Some(mut b), Some(mut c), Some(mut d)) =
        (values.next(), values.next(), values.next(), values.next())
    else {
        return false;
    };
    let (mut xx, mut xy, mut yy, mut xz, mut yz, mut zz) = (0., 0., 0., 0., 0., 0.);
    for e in values {
        let (x, y, z) = (c, b + d, a + e);
        xx += x * x;
        xy += x * y;
        yy += y * y;
        xz += x * z;
        yz += y * z;
        zz += z * z;
        (a, b, c, d) = (b, c, d, e);
    }
    let determinant = xx * yy - xy * xy;
    if determinant <= 0. {
        return false;
    }
    let fit = (xz * xz * yy + yz * yz * xx - 2. * xz * yz * xy) / determinant;
    zz - fit < xx * 0.0001
}
