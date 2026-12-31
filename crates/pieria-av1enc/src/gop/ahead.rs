//! A look at the pictures held back before their group is coded: how much worse one is
//! predicted from a picture several before it than from the one just before, on means of
//! 8 × 8 samples, which says how large a group the pictures bear.

/// The means of a picture's 8 × 8 squares of luma samples, each in 8 bits.
#[derive(Debug, Clone, Default)]
pub(super) struct Small {
    across: usize,
    down: usize,
    means: Vec<u8>,
}

/// How far a block of means is looked for, in means, each way.
const REACH: isize = 3;

impl Small {
    /// The means of the luma plane `y`, `width` samples wide, of `depth` bits; samples past
    /// the last whole square are left out.
    pub(super) fn of(y: &[u16], width: usize, depth: u8) -> Self {
        let (across, down) = (width / 8, y.len() / width.max(1) / 8);
        let mut means = Vec::with_capacity(across * down);
        let shift = 6 + u32::from(depth.saturating_sub(8));
        let mut sums = vec![0u32; across];
        for band in y.chunks_exact(width.max(1) * 8).take(down) {
            sums.fill(0);
            for row in band.chunks_exact(width.max(1)) {
                for (sum, eight) in sums.iter_mut().zip(row.chunks_exact(8)) {
                    *sum += eight.iter().map(|&s| u32::from(s)).sum::<u32>();
                }
            }
            means.extend(sums.iter().map(|&s| (s >> shift).min(255) as u8));
        }
        Self {
            across,
            down,
            means,
        }
    }

    /// The sum of absolute differences of the 8 × 8 means at `x`, `y` and `other`'s moved by
    /// `dx`, `dy`; none where those lie outside.
    fn sad(&self, other: &Self, (x, y): (usize, usize), (dx, dy): (isize, isize)) -> Option<u32> {
        let (ox, oy) = (x.checked_add_signed(dx)?, y.checked_add_signed(dy)?);
        if ox + 8 > self.across || oy + 8 > self.down {
            return None;
        }
        let mut sum = 0u32;
        for row in 0..8 {
            let a = self.means.get((y + row) * self.across + x..)?.get(..8)?;
            let b = other.means.get((oy + row) * self.across + ox..)?.get(..8)?;
            sum += a.iter().zip(b).map(|(&a, &b)| u32::from(a.abs_diff(b))).sum::<u32>();
        }
        Some(sum)
    }

    /// How far this picture lies from `other`, of the same size: the sum over its squares
    /// of 8 × 8 means of the least sum of absolute differences within [`REACH`].
    pub(super) fn apart(&self, other: &Self) -> u64 {
        let mut total = 0u64;
        for y in (0..self.down.saturating_sub(7)).step_by(8) {
            for x in (0..self.across.saturating_sub(7)).step_by(8) {
                let mut best = u32::MAX;
                for dy in -REACH..=REACH {
                    for dx in -REACH..=REACH {
                        if let Some(sad) = self.sad(other, (x, y), (dx, dy)) {
                            best = best.min(sad);
                        }
                    }
                }
                total += u64::from(best.min(64 * 255));
            }
        }
        total
    }
}
