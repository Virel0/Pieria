//! Where to start reading for a distant cut: video clocks, found by bisection.
use super::*;

enum Hint {
    Clock(i64, u64),
    End,
    Budget,
}

impl Opening {
    // A large picture can fill an entire probe. Missing a PES start
    // says nothing about its time. Look ahead under the same total search
    // budget, without accepting the scanned bytes as a verified cut.
    fn hint(&self, source: &impl Source, mut at: u64, budget: &mut usize) -> Result<Hint, Error> {
        let mut left = 8 * BLOCK;
        while left > 0 && at < self.size {
            let batch = if left == 8 * BLOCK { STEP } else { BATCH };
            // Only part of the last batch may fit. It can still hold the
            // clock immediately before the requested picture.
            let count = batch.min(left).min(*budget).min(
                usize::try_from((self.size - at).min(BATCH as u64)).map_err(|_| unsupported())?,
            );
            if count == 0 {
                return Ok(Hint::Budget);
            }
            *budget -= count;
            let bytes = read(source, at, count)?;
            // Remember the step containing the clock. The probe
            // itself may start deep inside the preceding picture.
            for step in bytes.chunks(STEP) {
                if let Some(time) = self.tables.clock(step)? {
                    return Ok(Hint::Clock(
                        time.try_into().map_err(|_| unsupported())?,
                        at / STEP as u64,
                    ));
                }
                at += step.len() as u64;
            }
            left -= count;
        }
        if at < self.size {
            return Err(unsupported());
        }
        Ok(Hint::End)
    }

    // As `hint` for a probe that can only improve a position already found.
    // Damage or a long gap there says nothing about that position.
    fn extra(&self, source: &impl Source, at: u64, budget: &mut usize) -> Result<Hint, Error> {
        match self.hint(source, at, budget) {
            Err(Error::Invalid { .. } | Error::Unsupported { .. }) => Ok(Hint::End),
            other => other,
        }
    }

    // Whether the packet window from `at` has room for a cut: it reaches a
    // quarter of a second past its end, for packed audio, or the file's end.
    // With no probe bytes left there is nothing better to look for either.
    fn covers(
        &self,
        source: &impl Source,
        at: u64,
        end: Option<i64>,
        budget: &mut usize,
    ) -> Result<bool, Error> {
        if at + LIMIT as u64 >= self.size {
            return Ok(true);
        }
        let Some(end) = end else {
            return Ok(false);
        };
        Ok(
            match self.extra(source, at + (LIMIT - BLOCK) as u64, budget)? {
                Hint::Clock(t, _) => t >= self.origin + end + SECOND / 4,
                Hint::End => false,
                Hint::Budget => true,
            },
        )
    }

    // Search by decode time, which remains ordered in streams with B pictures.
    // One second of lead permits a table repeat and a packed audio PES.
    // Report a tight fit when the search had to refine that lead or
    // exhausted its budget before establishing coverage.
    pub(super) fn offset(
        &self,
        source: &impl Source,
        start: i64,
        end: Option<i64>,
    ) -> Result<(u64, bool), Error> {
        if start <= SECOND {
            return Ok((0, false));
        }
        let target = self.origin + start - (self.video - self.clock.decode(0)) - SECOND;
        let (mut lo, mut hi) = (0, self.size.div_ceil(STEP as u64));
        // A dense burst can fill the whole window before the next IDR
        // or the last audio packet. Keep an observed clock with at least
        // 1/12 s of lead and the upper bound at which we first found it.
        // The lead is only a hint. The cut must still prove both tables,
        // both boundaries and the full soundtrack in one packet window.
        let mut shorter: Option<(u64, u64)> = None;
        // The first with at least a third of a second, for tables and audio.
        let mut roomy = None;
        let mut budget = 22 * BLOCK;
        let latest = target + SECOND - SECOND / 12;
        let slot = self.clock.slot(self.origin + start)?;
        let requested = self.clock.decode(slot);
        for step in 0..22 {
            if hi - lo <= 1 {
                let Some((mut best, mut upper)) = shorter else {
                    return Ok((lo * STEP as u64, false));
                };
                // Prefer the full second of history unless we can save at
                // least one MiB. Test that threshold first if necessary.
                let minimum = lo + (1024 * 1024_u64).div_ceil(STEP as u64);
                let tight = upper > minimum;
                if tight {
                    // Give up that history only for a window that needs the space.
                    let saves = |&p: &u64| p >= lo + (8 * BLOCK / STEP) as u64;
                    let at = roomy.filter(saves).unwrap_or(lo) * STEP as u64;
                    if self.covers(source, at, end, &mut budget)? {
                        return Ok((at, false));
                    }
                }
                for _ in step..22 {
                    if upper <= minimum {
                        break;
                    }
                    let pos = if best < minimum {
                        minimum
                    } else {
                        // Bisect the remaining bracket. Limit each jump to
                        // one probe span and stop within one step of the bound.
                        let gap = upper - best;
                        if gap <= 1 {
                            break;
                        }
                        best + (gap / 2).min((8 * BLOCK / STEP) as u64)
                    };
                    match self.extra(source, pos * STEP as u64, &mut budget)? {
                        // At the requested decode clock, keep a preceding
                        // step for repeated tables. At the clock immediately
                        // before it, use the step containing that picture.
                        Hint::Clock(t, found) if t == requested => {
                            best = best.max(found.saturating_sub(1));
                            break;
                        }
                        Hint::Clock(t, found) if t == self.clock.decode(slot - 1) => {
                            best = found;
                            break;
                        }
                        Hint::Clock(t, _) if t > target && t < requested => best = pos,
                        Hint::Clock(..) | Hint::End => upper = pos,
                        Hint::Budget => break,
                    }
                }
                return Ok((if best >= minimum { best } else { lo } * STEP as u64, tight));
            }
            let mid = (lo + hi) / 2;
            let at = mid * STEP as u64;
            match self.hint(source, at, &mut budget)? {
                Hint::Budget => {
                    return roomy
                        .or(shorter.map(|(pos, _)| pos))
                        .map(|pos| (pos * STEP as u64, true))
                        .ok_or_else(unsupported);
                }
                Hint::End => hi = mid,
                Hint::Clock(t, _) if t <= target => lo = mid,
                Hint::Clock(t, _) => {
                    if t <= latest && shorter.is_none() {
                        shorter = Some((mid, hi));
                    }
                    if t <= target + 2 * SECOND / 3 && roomy.is_none() {
                        roomy = Some(mid);
                    }
                    hi = mid;
                }
            }
        }
        Err(unsupported())
    }
}
