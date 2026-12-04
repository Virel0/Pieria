/// The length of one tick of a timestamp, as a fraction of a second: `num / den` seconds. A
/// Matroska file counts in nanoseconds (or a multiple), MPEG-TS in 1/90,000 s, an MP4 track in
/// whatever its header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeBase {
    num: u32,
    den: u32,
}

impl TimeBase {
    /// Nanoseconds: Matroska's default.
    pub const NANOSECONDS: Self = Self {
        num: 1,
        den: 1_000_000_000,
    };

    /// 1/90,000 of a second: MPEG-TS and HLS.
    pub const MPEG_90K: Self = Self {
        num: 1,
        den: 90_000,
    };

    /// `num / den` seconds per tick, if neither is zero.
    pub fn new(num: u32, den: u32) -> Option<Self> {
        (num != 0 && den != 0).then_some(Self { num, den })
    }

    /// Seconds per tick, as a fraction: (numerator, denominator).
    pub fn fraction(self) -> (u32, u32) {
        (self.num, self.den)
    }

    /// `ticks` of this time base in ticks of `to`, rounded to the nearest tick (halves away from
    /// zero); None if the result doesn't fit in an `i64`.
    pub fn rescale(self, ticks: i64, to: Self) -> Option<i64> {
        // ticks × (num / den) seconds ÷ (to.num / to.den) seconds per tick. Each factor fits in
        // 32 bits and ticks in 64, so the products fit in an i128.
        let top = i128::from(ticks)
            .checked_mul(i128::from(self.num))?
            .checked_mul(i128::from(to.den))?;
        let bottom = i128::from(self.den).checked_mul(i128::from(to.num))?;
        let half = bottom / 2;
        let rounded = if top >= 0 {
            top.checked_add(half)?
        } else {
            top.checked_sub(half)?
        };
        i64::try_from(rounded / bottom).ok()
    }
}

#[cfg(test)]
mod tests;
