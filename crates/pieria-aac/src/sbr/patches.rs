//! How SBR fills its range with copies of the core's subbands, as
//! `docs/observations/aac-sbr-patches.md` measured it: runs of target subbands, each a copy of
//! as many source subbands below the range, the source an even number of subbands lower.

use pieria_core::Error;

use super::Bands;
use crate::tables::{SBR_MAX_PATCHES, SBR_PATCH_GOAL};

/// One copy: target subbands `start` to `end` (not included) take source subbands from
/// `source` on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Patch {
    /// The first target subband.
    pub start: u8,
    /// The subband after the last target.
    pub end: u8,
    /// The source subband copied into `start`.
    pub source: u8,
}

/// The copies that fill one header's range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patches {
    list: [Patch; SBR_MAX_PATCHES + 1],
    len: usize,
}

impl Patches {
    /// The copies `bands` make at core sample rate index `rate`. Refused, as ffmpeg refuses
    /// them, are ranges that would take more than `SBR_MAX_PATCHES` copies, counting a short
    /// last one, or that the copies never fill.
    pub fn new(rate: usize, bands: &Bands) -> Result<Self, Error> {
        let invalid = |what| Error::Invalid { at: 0, what };
        let master = bands.master();
        let (&k0, &k2) = master
            .first()
            .zip(master.last())
            .ok_or(invalid("an SBR master table"))?;
        let k0 = i32::from(k0);
        let last = master.len() - 1;
        let goal = i32::from(SBR_PATCH_GOAL.get(rate).copied().unwrap_or_default());
        let mut k = if goal < i32::from(k2) {
            master
                .iter()
                .position(|&e| i32::from(e) >= goal)
                .unwrap_or(last)
        } else {
            last
        };
        let edge = |i: usize| i32::from(master.get(i).copied().unwrap_or_default());
        let mut out = Self {
            list: [Patch::default(); SBR_MAX_PATCHES + 1],
            len: 0,
        };
        let (mut usb, mut msb) = (i32::from(bands.first()), k0);
        let mut widths = [0i32; SBR_MAX_PATCHES + 1];
        let mut count = 0;
        for _ in 0..2 * master.len() {
            // The highest edge at or below the goal that sources from 1 up can reach, with
            // the shift kept even.
            let mut j = k;
            let mut sb = edge(j);
            let mut odd = (sb - 2 + k0).rem_euclid(2);
            while sb > k0 - 1 + msb - odd {
                j = j
                    .checked_sub(1)
                    .ok_or(invalid("an SBR range no copy can start"))?;
                sb = edge(j);
                odd = (sb - 2 + k0).rem_euclid(2);
            }
            let width = sb - usb;
            if width > 0 {
                let slot = widths
                    .get_mut(count)
                    .ok_or(invalid("an SBR range of more copies than SBR takes"))?;
                *slot = width;
                if let Some(p) = out.list.get_mut(count) {
                    *p = Patch {
                        start: usb as u8,
                        end: sb as u8,
                        source: (k0 - odd - width) as u8,
                    };
                }
                count += 1;
                usb = sb;
                msb = sb;
            } else {
                // No copy reaches past the range's start: the next draws on sources up to
                // the range's start, not the master table's.
                msb = usb;
            }
            if edge(k) - sb < 3 {
                k = last;
            }
            if usb == i32::from(k2) {
                break;
            }
        }
        if usb != i32::from(k2) {
            return Err(invalid("an SBR range the copies never fill"));
        }
        if count > SBR_MAX_PATCHES {
            return Err(invalid("an SBR range of more copies than SBR takes"));
        }
        // A last copy of fewer than three subbands is left out.
        if count > 1 && widths.get(count - 1).is_some_and(|&w| w < 3) {
            count -= 1;
        }
        out.len = count;
        Ok(out)
    }

    /// The copies, lowest first.
    pub fn as_slice(&self) -> &[Patch] {
        self.list.get(..self.len).unwrap_or_default()
    }

    /// The source subband copied into target subband `t`, if any copy reaches it.
    pub fn source(&self, t: u8) -> Option<u8> {
        self.as_slice()
            .iter()
            .find(|p| (p.start..p.end).contains(&t))
            .map(|p| p.source + (t - p.start))
    }
}

#[cfg(test)]
mod tests;
