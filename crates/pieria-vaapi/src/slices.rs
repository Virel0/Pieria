//! Where each NAL unit of a picture lies in its slice data.

use crate::error::DecodeError;

/// A start code's length: the front ends put `00 00 01` before each NAL unit, and VA-API's
/// slice offsets point past it, at the unit's header.
const START_CODE: u32 = 3;

/// Each NAL unit's offset (its header's) and size in a bitstream of `length` bytes whose units'
/// start codes are at `offsets`: each unit runs to the next start code, the last to the end.
/// Refused where the offsets don't increase, a unit is empty, or anything passes the end.
pub(crate) fn nal_ranges(offsets: &[u32], length: usize) -> Result<Vec<(u32, u32)>, DecodeError> {
    let length =
        u32::try_from(length).map_err(|_| DecodeError::Internal("slice data past 4 GiB"))?;
    let ends = offsets.iter().skip(1).copied().chain([length]);
    offsets
        .iter()
        .zip(ends)
        .map(|(&start, end)| {
            let header = start.saturating_add(START_CODE);
            if header >= end || end > length {
                return Err(DecodeError::Internal("slice offsets out of order"));
            }
            Ok((header, end - header))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_unit_runs_to_the_next_start_code() {
        assert_eq!(
            nal_ranges(&[0, 10, 25], 40).unwrap(),
            [(3, 7), (13, 12), (28, 12)]
        );
        assert_eq!(nal_ranges(&[], 0).unwrap(), []);
    }

    #[test]
    fn refuses_offsets_out_of_order_or_past_the_end() {
        assert!(nal_ranges(&[10, 5], 40).is_err());
        assert!(nal_ranges(&[0, 2], 40).is_err());
        assert!(nal_ranges(&[0, 39], 40).is_err());
        assert!(nal_ranges(&[50], 40).is_err());
        assert!(nal_ranges(&[u32::MAX], 40).is_err());
    }
}
