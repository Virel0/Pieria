//! Round each timestamp once, relative to the first presentation, including
//! when an independently requested cut starts partway through the cycle.
use super::{Error, Payload, pts, unsupported};

#[derive(Clone, Copy)]
pub(super) struct Clock {
    origin: i64,
    // Quarter ticks on the 90 kHz transport clock. 24000/1001 fps takes
    // 15015 quarters per picture, 60000/1001 takes 6006.
    step: i64,
    delay: i64,
}

fn round(quarters: i64) -> i64 {
    (quarters + 2 * quarters.signum()) / 4
}

impl Clock {
    pub(super) fn new((num, den): (u64, u64), first: &Payload) -> Result<Self, Error> {
        if num == 0
            || den == 0
            || den > 1001
            || !(15..=60).contains(&(num / den))
            || (90_000 * den % num != 0 && !matches!((num, den), (24_000 | 60_000, 1001)))
        {
            return Err(unsupported());
        }
        let step = i64::try_from(360_000 * den / num).map_err(|_| unsupported())?;
        let origin = pts(first)?;
        let dts = first
            .dts
            .map(i64::try_from)
            .transpose()
            .map_err(|_| unsupported())?
            .unwrap_or(origin);
        let ticks = origin - dts;
        if !(0..=step * 4).contains(&ticks) {
            return Err(unsupported());
        }
        // Integral-rate sources may have a fixed subframe decode offset.
        // Recover the exact preroll for fractional rates before rounding.
        let delay = if step % 4 == 0 {
            ticks * 4
        } else {
            let quarters = (ticks * 4 + step / 2) / step * step;
            if round(quarters) != ticks {
                return Err(unsupported());
            }
            quarters
        };
        Ok(Self {
            origin,
            step,
            delay,
        })
    }

    // The transport supplies 33-bit timestamps. Slot indices come from
    // those timestamps or a bounded window of pictures.
    pub(super) fn presentation(self, index: i64) -> i64 {
        self.origin + round(index * self.step)
    }

    pub(super) fn decode(self, index: i64) -> i64 {
        self.origin + round(index * self.step - self.delay)
    }

    pub(super) fn slot(self, pts: i64) -> Result<i64, Error> {
        let index = ((pts - self.origin) * 4 + self.step / 2) / self.step;
        (index >= 0 && self.presentation(index) == pts)
            .then_some(index)
            .ok_or_else(unsupported)
    }

    pub(super) fn span(self) -> i64 {
        self.step * 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preroll_and_reordered_pictures_share_the_original_phase() {
        let mut p = Payload {
            pid: 256,
            offset: 0,
            pts: Some(133508),
            dts: Some(126000),
            data: vec![],
        };
        let clock = Clock::new((24000, 1001), &p).unwrap();
        for (i, time) in [126000, 129754, 133508, 137262, 141016, 144769, 148523]
            .into_iter()
            .enumerate()
        {
            assert_eq!(clock.decode(i as i64), time);
        }
        assert_eq!(clock.decode(48), 306181);
        assert_eq!(clock.presentation(48), 313688);
        for i in [1, 2, 3, 4, 172627, 172628, 172629, 172630, 172631] {
            let time = 133508 + (i * 90000 * 1001 + 12000) / 24000;
            assert_eq!(clock.presentation(i), time);
            assert_eq!(clock.slot(time), Ok(i));
            assert!(clock.slot(time - 1).is_err());
            assert!(clock.slot(time + 1).is_err());
        }
        p.dts = Some(126001);
        assert!(Clock::new((24000, 1001), &p).is_err());
    }

    #[test]
    fn half_ticks_keep_the_sixty_frame_clock_through_reordering_and_seeks() {
        // Two pictures of decoding lead. At 60000/1001 fps each odd
        // distance falls on a half tick relative to the first picture.
        let mut first = Payload {
            pid: 256,
            offset: 0,
            pts: Some(129003),
            dts: Some(126000),
            data: vec![],
        };
        let clock = Clock::new((60000, 1001), &first).unwrap();
        assert_eq!(clock.decode(0), 126000);
        assert_eq!(clock.decode(1), 127501);
        assert_eq!(clock.decode(2), 129003);
        for i in [0, 1, 2, 119, 238, 357, 476, 5_178_819] {
            let pts = 129003 + (i * 3003 + 1) / 2;
            assert_eq!(clock.presentation(i), pts);
            assert_eq!(clock.decode(i + 2), pts);
            assert_eq!(clock.slot(pts), Ok(i));
            assert!(clock.slot(pts + 1).is_err());
            assert!(clock.slot(pts - 1).is_err());
        }
        assert!(Clock::new((59999, 1001), &first).is_err());
        first.dts = Some(126001);
        assert!(Clock::new((60000, 1001), &first).is_err());
    }
}
