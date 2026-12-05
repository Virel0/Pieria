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
