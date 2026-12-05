//! Undoing stereo decorrelation (RFC 9639, 4.2): left and right from left and side, side and
//! right, or mid and side.

use pieria_core::Error;

use crate::header::Stereo;
use crate::predict::{Range, Sample};

/// Works out `left` and `right` from a stereo frame's two subframes, `first` and `second`,
/// coded as `stereo` says; every sample worked out must be within `range`, the frame's bit
/// depth.
pub(crate) fn restore<A: Sample, B: Sample>(
    stereo: Stereo,
    first: &[A],
    second: &[B],
    left: &mut [i32],
    right: &mut [i32],
    range: Range,
) -> Result<(), Error> {
    if let (Some(first), Some(second)) = (A::as_i32_ref(first), B::as_i32_ref(second))
        && range.bits() <= 30
    {
        return restore_narrow(stereo, first, second, left, right, range);
    }
    let pairs = first.iter().zip(second).zip(left.iter_mut().zip(right));
    // Out-of-range samples are noted as they go and refused at the end, so the loops have no
    // branch in them and run on vector units.
    let mut outside = false;
    let mut put = |l: i64, r: i64, to: (&mut i32, &mut i32)| {
        outside |= !range.contains(l) | !range.contains(r);
        (*to.0, *to.1) = (l as i32, r as i32);
    };
    match stereo {
        Stereo::Independent(_) => {}
        Stereo::LeftSide => {
            for ((&l, &side), to) in pairs {
                let (l, side) = (l.into(), side.into());
                put(l, l - side, to);
            }
        }
        Stereo::SideRight => {
            for ((&side, &r), to) in pairs {
                let (side, r) = (side.into(), r.into());
                put(side + r, r, to);
            }
        }
        Stereo::MidSide => {
            for ((&mid, &side), to) in pairs {
                let (mid, side): (i64, i64) = (mid.into(), side.into());
                let mid = (mid << 1) | (side & 1);
                put((mid + side) >> 1, (mid - side) >> 1, to);
            }
        }
    }
    if outside {
        return Err(Error::Invalid {
            at: range.at(),
            what: "a stereo sample outside the frame's bit depth",
        });
    }
    Ok(())
}

/// [`restore`] for frames of at most 30 bits, whose subframes are `i32`: every sum and
/// difference then fits 32 bits (a side channel of 31 bits and a channel of 30 add up to less
/// than 2^31 in size), so the loops run on 32-bit vector lanes, which every vector unit
/// multiplies and compares at full width.
fn restore_narrow(
    stereo: Stereo,
    first: &[i32],
    second: &[i32],
    left: &mut [i32],
    right: &mut [i32],
    range: Range,
) -> Result<(), Error> {
    let pairs = first.iter().zip(second).zip(left.iter_mut().zip(right));
    let (low, span) = range.narrow();
    let mut outside = false;
    let mut put = |l: i32, r: i32, to: (&mut i32, &mut i32)| {
        outside |= (l.wrapping_sub(low) as u32 > span) | (r.wrapping_sub(low) as u32 > span);
        (*to.0, *to.1) = (l, r);
    };
    match stereo {
        Stereo::Independent(_) => {}
        Stereo::LeftSide => {
            for ((&l, &side), to) in pairs {
                put(l, l.wrapping_sub(side), to);
            }
        }
        Stereo::SideRight => {
            for ((&side, &r), to) in pairs {
                put(side.wrapping_add(r), r, to);
            }
        }
        Stereo::MidSide => {
            for ((&mid, &side), to) in pairs {
                let mid = mid.wrapping_shl(1) | (side & 1);
                put(mid.wrapping_add(side) >> 1, mid.wrapping_sub(side) >> 1, to);
            }
        }
    }
    if outside {
        return Err(Error::Invalid {
            at: range.at(),
            what: "a stereo sample outside the frame's bit depth",
        });
    }
    Ok(())
}
