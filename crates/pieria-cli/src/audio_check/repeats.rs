//! Look for an exact loop of a short decoded passage, at common frame lengths.
//! Compare whole groups and tolerate an unaligned first group. Never hash audio.
use std::collections::VecDeque;

const GROUP: usize = 64;
const LAGS: [usize; 7] = [256, 512, 960, 1024, 1152, 1536, 2048];
const HISTORY: usize = 2048 / GROUP;

/// Recent groups and the length of the current match at each distance.
pub(super) struct Repeats {
    history: VecDeque<[f32; GROUP]>,
    group: [f32; GROUP],
    used: usize,
    matches: [usize; LAGS.len()],
    notified: bool,
}

impl Default for Repeats {
    fn default() -> Self {
        Self {
            history: VecDeque::with_capacity(HISTORY),
            group: [0.; GROUP],
            used: 0,
            matches: [0; LAGS.len()],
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
        let mut found = None;
        let mut continuing = false;
        for (lag, count) in LAGS.into_iter().zip(&mut self.matches) {
            let groups = lag / GROUP;
            let previous = self
                .history
                .len()
                .checked_sub(groups)
                .and_then(|n| self.history.get(n));
            if previous != Some(&self.group) {
                *count = 0;
                continue;
            }
            *count = count.saturating_add(GROUP);
            if *count >= 2 * lag - GROUP {
                continuing = true;
                // Check once for this run, even if silence lasts for hours.
                if !self.notified
                    && *count == 2 * lag - GROUP
                    && varied(
                        self.history
                            .iter()
                            .rev()
                            .take(groups)
                            .rev()
                            .flatten()
                            .copied(),
                    )
                {
                    self.notified = true;
                    found = Some((at + 1).saturating_sub((lag + *count) as u64));
                }
            }
        }
        if !continuing {
            self.notified = false;
        }
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(self.group);
        found
    }
}

// Exclude quiet material, DC and simple tones. For a sine, the sum of the
// neighbours is a constant times the middle sample. Fit that factor over
// the period and require a residual above the quantization floor.
fn varied(mut samples: impl Iterator<Item = f32>) -> bool {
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
    peak >= 0.02 && power > 0. && sides - cross * cross / power > power * 1e-5
}
