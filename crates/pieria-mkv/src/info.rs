//! The segment's information (RFC 9559, section 5.1.2): how long a tick is, and how long the
//! segment lasts.

use pieria_core::Error;

use crate::ebml::{children, float, uint};
use crate::ids;

/// Matroska's tick when the file doesn't say: one millisecond.
const DEFAULT_TIMESTAMP_SCALE: u64 = 1_000_000;

/// A segment's timing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    /// How many nanoseconds one tick of the segment's timestamps lasts.
    pub timestamp_scale: u64,
    /// How long the segment lasts, in nanoseconds, if the file says.
    pub duration_ns: Option<u64>,
}

pub(crate) fn parse(body: &[u8], at: u64) -> Result<Info, Error> {
    let mut scale = DEFAULT_TIMESTAMP_SCALE;
    let mut duration = None;
    for child in children(body, at) {
        let child = child?;
        match child.id {
            ids::TIMESTAMP_SCALE => scale = uint(child.body, child.at)?,
            ids::DURATION => duration = Some(float(child.body, child.at)?),
            _ => {}
        }
    }
    if scale == 0 {
        return Err(Error::Invalid {
            at,
            what: "a timestamp scale of zero",
        });
    }
    Ok(Info {
        timestamp_scale: scale,
        duration_ns: duration.and_then(|ticks| nanoseconds(ticks, scale)),
    })
}

/// A duration of `ticks` (a float in the file) as whole nanoseconds; None if it's not a
/// positive, finite length that fits.
fn nanoseconds(ticks: f64, scale: u64) -> Option<u64> {
    let ns = (ticks * scale as f64).round();
    (ns.is_finite() && ns > 0.0 && ns < u64::MAX as f64).then_some(ns as u64)
}

#[cfg(test)]
mod tests;
