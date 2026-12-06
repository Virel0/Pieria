//! Rebuilding 32-bit floats from WavPack's integers (`docs/observations/wavpack-float.md`):
//! each integer is a mantissa scaled to the block's largest exponent, normalised back, with
//! what the integers can't hold (shifted-out bits, zeros' signs and bits, infinities and NaNs)
//! read from the extra bitstream as the float flags say.

use crate::bits::Bits;

/// The float flags.
const SHIFT_ONES: u8 = 0x01;
const SHIFT_SAME: u8 = 0x02;
const SHIFT_SENT: u8 = 0x04;
const ZEROS_SENT: u8 = 0x08;
const NEG_ZEROS: u8 = 0x10;

/// The integer that stands for an infinity or a NaN: 2^24.
const SPECIAL: i32 = 0x100_0000;
/// The mantissa's implicit top bit.
const TOP: i32 = 0x80_0000;

/// A block's float sub-block.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FloatInfo {
    flags: u8,
    shift: u32,
    max_exponent: u32,
}

impl From<[u8; 4]> for FloatInfo {
    fn from([flags, shift, max_exponent, _]: [u8; 4]) -> Self {
        Self {
            flags,
            shift: u32::from(shift),
            max_exponent: u32::from(max_exponent),
        }
    }
}

/// Turns `values` into the bits of floats, in place, reading `extra` where the flags say, and
/// gives the extra bitstream's checksum of the floats.
pub(crate) fn rebuild(
    values: &mut [i32],
    info: &FloatInfo,
    mut extra: Option<&mut Bits<'_>>,
) -> u32 {
    let mut crc = u32::MAX;
    for v in values.iter_mut() {
        let (sign, exponent, mantissa) = one(*v, info, extra.as_deref_mut());
        crc = crc
            .wrapping_mul(27)
            .wrapping_add(mantissa.wrapping_mul(9))
            .wrapping_add(exponent.wrapping_mul(3))
            .wrapping_add(sign);
        *v = (sign << 31 | (exponent & 0xFF) << 23 | (mantissa & 0x7F_FFFF)) as i32;
    }
    crc
}

/// One float's sign, exponent and mantissa.
fn one(value: i32, info: &FloatInfo, mut extra: Option<&mut Bits<'_>>) -> (u32, u32, u32) {
    let bit = |extra: &mut Option<&mut Bits<'_>>| extra.as_deref_mut().is_some_and(Bits::bit);
    let read = |extra: &mut Option<&mut Bits<'_>>, n| extra.as_deref_mut().map_or(0, |b| b.read(n));
    let mut exponent = info.max_exponent;
    if value == 0 {
        if info.flags & ZEROS_SENT != 0 && extra.is_some() {
            if bit(&mut extra) {
                let mantissa = read(&mut extra, 23);
                let exponent = if exponent >= 25 {
                    read(&mut extra, 8)
                } else {
                    0
                };
                return (u32::from(bit(&mut extra)), exponent, mantissa);
            }
            if info.flags & NEG_ZEROS != 0 {
                return (u32::from(bit(&mut extra)), 0, 0);
            }
        }
        return (0, 0, 0);
    }
    let mut v = value.wrapping_shl(info.shift);
    let sign = u32::from(v < 0);
    v = v.wrapping_abs();
    if v == SPECIAL {
        let mantissa = if bit(&mut extra) {
            read(&mut extra, 23)
        } else {
            0
        };
        return (sign, 255, mantissa);
    }
    let mut shifted = 0;
    if exponent > 0 {
        while v & TOP == 0 {
            exponent -= 1;
            if exponent == 0 {
                break;
            }
            shifted += 1;
            v = v.wrapping_shl(1);
        }
    }
    if shifted > 0 {
        let mask = ((1u64 << shifted.min(32)) - 1) as i32;
        if info.flags & SHIFT_ONES != 0 || (info.flags & SHIFT_SAME != 0 && bit(&mut extra)) {
            v |= mask;
        } else if info.flags & SHIFT_SENT != 0 {
            v |= read(&mut extra, shifted.min(32)) as i32 & mask;
        }
    }
    (sign, exponent, v as u32 & 0x7F_FFFF)
}

#[cfg(test)]
mod tests;
